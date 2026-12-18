use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;

/// Numbered migrations, applied in order; `PRAGMA user_version` records the last applied number.
const MIGRATIONS: &[(i64, &str)] = &[(1, include_str!("../migrations/001_init.sql"))];

pub struct Store {
    #[allow(dead_code)] // read by query methods added in later tasks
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
    #[allow(dead_code)]
    pub(crate) fn audit(conn: &Connection, actor: &str, action: &str, subject: &str, at: i64) -> Result<()> {
        conn.execute(
            "INSERT INTO audit (actor, action, subject, at) VALUES (?1, ?2, ?3, ?4)",
            (actor, action, subject, at),
        )?;
        Ok(())
    }

    #[cfg(test)]
    fn table_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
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
        assert_eq!((v, n), (1, 1));
    }
}
