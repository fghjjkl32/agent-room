use anyhow::{bail, Result};
use proto::{Autonomy, MemberId, RoomId};
use rusqlite::Connection;
use std::path::Path;

/// Numbered migrations, applied in order; `PRAGMA user_version` records the last applied number.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/001_init.sql")),
    (2, include_str!("../migrations/002_join.sql")),
];

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    /// Opens (creating if needed) a file-backed store in WAL mode.
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Store> {
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut conn)?;
        Ok(Store { conn })
    }

    /// Appends an audit row; every mutating store method calls this in its own transaction.
    pub(crate) fn audit(conn: &Connection, actor: &str, action: &str, subject: &str, at: i64) -> Result<()> {
        conn.execute(
            "INSERT INTO audit (actor, action, subject, at) VALUES (?1, ?2, ?3, ?4)",
            (actor, action, subject, at),
        )?;
        Ok(())
    }

    /// Returns the room row, creating it from the given settings on first run.
    pub fn ensure_room(&mut self, name: &str, room_max: Autonomy, thread_cap: u32, now: i64) -> Result<RoomRow> {
        if let Some(row) = self.room()? {
            return Ok(row);
        }
        let id = RoomId::new();
        self.conn.execute(
            "INSERT INTO rooms (id, name, room_max, thread_cap, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            (id.as_str(), name, autonomy_str(room_max), thread_cap, now),
        )?;
        Ok(RoomRow { id, name: name.to_string(), room_max, thread_cap })
    }

    pub fn room(&self) -> Result<Option<RoomRow>> {
        let mut stmt = self.conn.prepare("SELECT id, name, room_max, thread_cap FROM rooms LIMIT 1")?;
        let mut rows = stmt.query([])?;
        let Some(r) = rows.next()? else { return Ok(None) };
        let (id, name, max, cap): (String, String, String, u32) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        Ok(Some(RoomRow { id: RoomId(id), name, room_max: parse_autonomy(&max)?, thread_cap: cap }))
    }

    /// Stores the hash of a fresh single-use invite secret.
    pub fn insert_invite(&mut self, room: &RoomId, code_hash: &str, now: i64, expires_at: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO invites (code_hash, room_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            (code_hash, room.as_str(), now, expires_at),
        )?;
        Store::audit(&tx, "owner", "invite_created", room.as_str(), now)?;
        tx.commit()?;
        Ok(())
    }

    /// Consumes the invite and creates a pending member in one transaction.
    /// A secret that is unknown, used or expired creates nothing.
    pub fn join(&mut self, req: &JoinRequest<'_>) -> Result<JoinOutcome> {
        let tx = self.conn.transaction()?;
        let invite: Option<(String, Option<String>, i64)> = tx
            .query_row(
                "SELECT room_id, used_by, expires_at FROM invites WHERE code_hash = ?1",
                [req.code_hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;
        let Some((room_id, used_by, expires_at)) = invite else { return Ok(JoinOutcome::Invalid) };
        if used_by.is_some() {
            return Ok(JoinOutcome::Used);
        }
        if expires_at <= req.now {
            return Ok(JoinOutcome::Expired);
        }
        let member = MemberId::new();
        tx.execute(
            "INSERT INTO members (id, room_id, name, token_hash, status, created_at, poll_hash)
             VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6)",
            (member.as_str(), &room_id, req.name, req.placeholder_hash, req.now, req.poll_hash),
        )?;
        tx.execute(
            "UPDATE invites SET used_by = ?1, used_at = ?2 WHERE code_hash = ?3 AND used_by IS NULL",
            (member.as_str(), req.now, req.code_hash),
        )?;
        Store::audit(&tx, member.as_str(), "join_requested", req.name, req.now)?;
        tx.commit()?;
        Ok(JoinOutcome::Pending(member))
    }

    /// Status of a join request, only if `poll_hash` matches.
    pub fn join_status(&self, member: &MemberId, poll_hash: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare("SELECT status FROM members WHERE id = ?1 AND poll_hash = ?2")?;
        let mut rows = stmt.query((member.as_str(), poll_hash))?;
        Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
    }

    /// Pending -> approved, replacing the placeholder with the real token hash.
    pub fn approve_member(&mut self, member: &MemberId, token_hash: &str, now: i64) -> Result<()> {
        self.decide(member, "approved", Some(token_hash), "member_approved", now)
    }

    pub fn reject_member(&mut self, member: &MemberId, now: i64) -> Result<()> {
        self.decide(member, "rejected", None, "member_rejected", now)
    }

    fn decide(&mut self, member: &MemberId, status: &str, token_hash: Option<&str>, action: &str, now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let n = match token_hash {
            Some(h) => tx.execute(
                "UPDATE members SET status = ?1, token_hash = ?2 WHERE id = ?3 AND status = 'pending'",
                (status, h, member.as_str()),
            )?,
            None => tx.execute(
                "UPDATE members SET status = ?1 WHERE id = ?2 AND status = 'pending'",
                (status, member.as_str()),
            )?,
        };
        if n != 1 {
            bail!("member {member} is not pending");
        }
        Store::audit(&tx, "owner", action, member.as_str(), now)?;
        tx.commit()?;
        Ok(())
    }

    /// Resolves a bearer token hash to an approved member.
    pub fn member_by_token(&self, token_hash: &str) -> Result<Option<MemberId>> {
        let mut stmt = self.conn.prepare("SELECT id FROM members WHERE token_hash = ?1 AND status = 'approved'")?;
        let mut rows = stmt.query([token_hash])?;
        Ok(rows.next()?.map(|r| r.get::<_, String>(0)).transpose()?.map(MemberId))
    }

    #[cfg(test)]
    fn table_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRow {
    pub id: RoomId,
    pub name: String,
    pub room_max: Autonomy,
    pub thread_cap: u32,
}

pub struct JoinRequest<'a> {
    pub code_hash: &'a str,
    pub name: &'a str,
    pub poll_hash: &'a str,
    /// Hash of a random value; keeps `token_hash` unique until approval.
    pub placeholder_hash: &'a str,
    pub now: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JoinOutcome {
    Pending(MemberId),
    Invalid,
    Used,
    Expired,
}

fn autonomy_str(a: Autonomy) -> &'static str {
    match a {
        Autonomy::A => "A",
        Autonomy::B => "B",
        Autonomy::C => "C",
    }
}

fn parse_autonomy(s: &str) -> Result<Autonomy> {
    Ok(match s {
        "A" => Autonomy::A,
        "B" => Autonomy::B,
        "C" => Autonomy::C,
        other => bail!("unknown autonomy {other:?} in store"),
    })
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_create_all_tables() {
        let store = Store::open_in_memory().unwrap();
        let names = store.table_names().unwrap();
        for t in ["rooms", "invites", "members", "agents", "tasks", "messages", "artifacts", "audit"] {
            assert!(names.iter().any(|n| n == t), "missing table {t}");
        }
    }

    #[test]
    fn file_store_reopens_without_remigrating_and_audit_inserts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("host.db");
        {
            let s = Store::open(&p).unwrap();
            Store::audit(&s.conn, "owner", "test", "x", 1).unwrap();
        }
        let s = Store::open(&p).unwrap();
        let v: i64 = s.conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        let n: i64 = s.conn.query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0)).unwrap();
        assert_eq!((v, n), (2, 1));
    }
}
