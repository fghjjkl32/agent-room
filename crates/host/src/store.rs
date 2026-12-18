use anyhow::{bail, Result};
use proto::{
    scope_allows, AgentId, AgentInfo, AgentRegistration, AgentStatus, Autonomy, CapabilityInfo, MemberId, RejectedCapability,
    RoomId, ScopeRule,
};
use rusqlite::Connection;
use std::path::Path;

/// Numbered migrations, applied in order; `PRAGMA user_version` records the last applied number.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/001_init.sql")),
    (2, include_str!("../migrations/002_join.sql")),
    (3, include_str!("../migrations/003_agents.sql")),
    (4, include_str!("../migrations/004_tasks.sql")),
    (5, include_str!("../migrations/005_threads.sql")),
    (6, include_str!("../migrations/006_workspaces.sql")),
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

    /// Creates the room on first start. On later starts the stored room is reopened: its id and
    /// name stay (members and invites know the room by them), while the settings `room_max` and
    /// `thread_cap` follow what the owner passed this time.
    pub fn ensure_room(&mut self, name: &str, room_max: Autonomy, thread_cap: u32, now: i64) -> Result<(RoomRow, RoomOpened)> {
        if let Some(row) = self.room()? {
            if row.room_max != room_max || row.thread_cap != thread_cap {
                let tx = self.conn.transaction()?;
                tx.execute("UPDATE rooms SET room_max = ?1, thread_cap = ?2 WHERE id = ?3", (autonomy_str(room_max), thread_cap, row.id.as_str()))?;
                let detail = format!("room_max {} -> {}, thread_cap {} -> {thread_cap}", autonomy_str(row.room_max), autonomy_str(room_max), row.thread_cap);
                Store::audit(&tx, "owner", "room_settings_changed", &detail, now)?;
                tx.commit()?;
            }
            let opened = RoomOpened::Reopened { requested_name: name.to_string() };
            return Ok((RoomRow { room_max, thread_cap, ..row }, opened));
        }
        let id = RoomId::new();
        self.conn.execute(
            "INSERT INTO rooms (id, name, room_max, thread_cap, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            (id.as_str(), name, autonomy_str(room_max), thread_cap, now),
        )?;
        Ok((RoomRow { id, name: name.to_string(), room_max, thread_cap }, RoomOpened::Created))
    }

    /// Members waiting for the owner's decision, oldest first: (id, name).
    pub fn pending_members(&self) -> Result<Vec<(MemberId, String)>> {
        let mut stmt = self.conn.prepare("SELECT id, name FROM members WHERE status = 'pending' ORDER BY created_at, rowid")?;
        let rows = stmt.query_map([], |r| Ok((MemberId(r.get(0)?), r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Pending and approved members: (id, name, status), in join order.
    pub fn members(&self) -> Result<Vec<(MemberId, String, String)>> {
        let mut stmt = self.conn.prepare("SELECT id, name, status FROM members WHERE status IN ('pending','approved') ORDER BY created_at, rowid")?;
        let rows = stmt.query_map([], |r| Ok((MemberId(r.get(0)?), r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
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

    /// Room-wide scope rules (spec §12.5).
    pub fn scope_rules(&self) -> Result<Vec<ScopeRule>> {
        let json: String = self.conn.query_row("SELECT scope_rules FROM rooms LIMIT 1", [], |r| r.get(0))?;
        Ok(serde_json::from_str(&json)?)
    }

    /// Replaces the room rules and re-filters every registered agent from what its member submitted.
    pub fn set_scope_rules(&mut self, rules: &[ScopeRule], now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE rooms SET scope_rules = ?1", [serde_json::to_string(rules)?])?;
        let rows: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT id, submitted_capabilities FROM agents")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for (id, submitted) in rows {
            let submitted: Vec<CapabilityInfo> = serde_json::from_str(&submitted)?;
            let (kept, _) = filter_capabilities(rules, submitted);
            tx.execute(
                "UPDATE agents SET capabilities = ?1, updated_at = ?2 WHERE id = ?3",
                (serde_json::to_string(&kept)?, now, id),
            )?;
        }
        Store::audit(&tx, "owner", "scope_rules_changed", &serde_json::to_string(rules)?, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces the member's agents. Agents are matched by name so ids stay stable; capabilities
    /// outside the room scope are not registered and come back as rejections.
    pub fn register_agents(
        &mut self,
        member: &MemberId,
        regs: &[AgentRegistration],
        now: i64,
    ) -> Result<Vec<RejectedCapability>> {
        let rules = self.scope_rules()?;
        let tx = self.conn.transaction()?;
        let mut rejected = Vec::new();
        let mut keep_ids = Vec::new();
        for reg in regs {
            let existing: Option<String> = tx
                .query_row("SELECT id FROM agents WHERE member_id = ?1 AND name = ?2", (member.as_str(), &reg.name), |r| r.get(0))
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })?;
            let id = existing.unwrap_or_else(|| AgentId::new().0);
            let (kept, refused) = filter_capabilities(&rules, reg.capabilities.clone());
            rejected.extend(refused.into_iter().map(|capability| RejectedCapability {
                agent: reg.name.clone(),
                capability,
                reason: "out_of_room_scope".into(),
            }));
            tx.execute(
                "INSERT INTO agents (id, member_id, name, runtime, capabilities, submitted_capabilities, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET runtime = excluded.runtime, capabilities = excluded.capabilities,
                     submitted_capabilities = excluded.submitted_capabilities, updated_at = excluded.updated_at",
                (
                    &id,
                    member.as_str(),
                    &reg.name,
                    &reg.runtime,
                    serde_json::to_string(&kept)?,
                    serde_json::to_string(&reg.capabilities)?,
                    now,
                ),
            )?;
            keep_ids.push(id);
        }
        let stale: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM agents WHERE member_id = ?1")?;
            let ids = stmt.query_map([member.as_str()], |r| r.get::<_, String>(0))?;
            ids.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for id in stale.into_iter().filter(|id| !keep_ids.contains(id)) {
            tx.execute("DELETE FROM agents WHERE id = ?1", [&id])?;
        }
        Store::audit(&tx, member.as_str(), "agents_registered", &regs.len().to_string(), now)?;
        tx.commit()?;
        Ok(rejected)
    }

    /// All agents in the room. Status is always `Offline` here; presence is layered on by the host.
    pub fn agents(&self) -> Result<Vec<AgentInfo>> {
        let mut stmt =
            self.conn.prepare("SELECT a.id, a.member_id, a.name, a.runtime, a.capabilities, COALESCE(m.name, '') FROM agents a LEFT JOIN members m ON m.id = a.member_id ORDER BY a.name, a.id")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, member, name, runtime, caps, member_name) = row?;
            out.push(AgentInfo {
                id: AgentId(id),
                member_id: MemberId(member),
                member_name,
                name,
                runtime,
                capabilities: serde_json::from_str(&caps)?,
                status: AgentStatus::Offline,
            });
        }
        Ok(out)
    }

    /// Whether the agent currently holds a claim on a task. This is the hook presence uses for
    /// `Busy`; Task 5 defines claiming and may refine the query.
    pub fn agent_has_claim(&self, agent: &AgentId) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE claimed_by = ?1 AND state IN ('claimed', 'paused')",
            [agent.as_str()],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    #[cfg(test)]
    fn table_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

/// How [`Store::ensure_room`] got the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomOpened {
    Created,
    /// The room stored in this folder was reopened; `requested_name` is the name passed this time
    /// (it may differ from the stored one, which is kept).
    Reopened { requested_name: String },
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

/// Splits capabilities into those passing the room rules and the names of those that do not.
fn filter_capabilities(rules: &[ScopeRule], caps: Vec<CapabilityInfo>) -> (Vec<CapabilityInfo>, Vec<String>) {
    let mut refused = Vec::new();
    let kept = caps
        .into_iter()
        .filter(|c| {
            let ok = scope_allows(rules, Path::new(&c.workdir), c.repo.as_deref(), Path::new(&c.home));
            if !ok {
                refused.push(c.name.clone());
            }
            ok
        })
        .collect();
    (kept, refused)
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
        for t in ["rooms", "invites", "members", "agents", "tasks", "messages", "artifacts", "audit", "worklog"] {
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
        assert_eq!((v, n), (6, 1));
    }

    #[test]
    fn reopening_keeps_id_and_name_but_applies_settings() {
        let mut s = Store::open_in_memory().unwrap();
        let (first, how) = s.ensure_room("디자인팀", Autonomy::B, 20, 1).unwrap();
        assert_eq!(how, RoomOpened::Created);
        let (again, how) = s.ensure_room("다른이름", Autonomy::A, 30, 2).unwrap();
        assert_eq!(how, RoomOpened::Reopened { requested_name: "다른이름".into() });
        assert_eq!((again.id.clone(), again.name.as_str()), (first.id.clone(), "디자인팀"));
        assert_eq!((again.room_max, again.thread_cap), (Autonomy::A, 30));
        // Persisted, not only returned, and both changes are in the audit log.
        let stored = s.room().unwrap().unwrap();
        assert_eq!((stored.room_max, stored.thread_cap), (Autonomy::A, 30));
        let detail: String = s.conn.query_row("SELECT subject FROM audit WHERE action = 'room_settings_changed'", [], |r| r.get(0)).unwrap();
        assert_eq!(detail, "room_max B -> A, thread_cap 20 -> 30");
    }

    #[test]
    fn members_in_the_same_millisecond_keep_join_order() {
        let mut s = Store::open_in_memory().unwrap();
        let (room, _) = s.ensure_room("방", Autonomy::B, 20, 1).unwrap();
        // Ids are random, so the later join may sort first by id; insertion order must win.
        for (id, status) in [("m-z", "pending"), ("m-a", "pending"), ("m-m", "approved")] {
            s.conn
                .execute(
                    "INSERT INTO members (id, room_id, name, token_hash, status, created_at, poll_hash) VALUES (?1, ?2, ?1, ?1, ?3, 5, '')",
                    (id, room.id.as_str(), status),
                )
                .unwrap();
        }
        let pending: Vec<String> = s.pending_members().unwrap().into_iter().map(|(m, _)| m.0).collect();
        assert_eq!(pending, ["m-z", "m-a"]);
        let all: Vec<String> = s.members().unwrap().into_iter().map(|(m, _, _)| m.0).collect();
        assert_eq!(all, ["m-z", "m-a", "m-m"]);
    }
}
