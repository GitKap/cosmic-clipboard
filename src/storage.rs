use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use rusqlite::Connection;

const MAX_ENTRIES: i64 = 200;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub id: i64,
    pub content: String,
    pub copied_at: String,
}

pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn new() -> Result<Self> {
        let db_path = Self::db_path()?;
        Self::open(db_path)
    }

    pub fn open(db_path: PathBuf) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .with_context(|| format!("failed to set permissions on {}", parent.display()))?;
        }

        let conn = Connection::open(&db_path)
            .with_context(|| format!("failed to open database at {}", db_path.display()))?;

        if db_path.exists() {
            fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("failed to set permissions on {}", db_path.display()))?;
        }

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content TEXT NOT NULL,
                copied_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            CREATE INDEX IF NOT EXISTS idx_history_content ON history(content);
            CREATE INDEX IF NOT EXISTS idx_history_copied_at ON history(copied_at DESC);",
        )
        .context("failed to initialize database schema")?;

        // Re-apply permissions after schema creation (SQLite may recreate the file)
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600)).ok();

        Ok(Self { conn })
    }

    pub fn db_path() -> Result<PathBuf> {
        let data_dir = dirs::data_dir().context("could not determine data directory")?;
        Ok(data_dir.join("cosmic-clipboard").join("history.db"))
    }

    pub fn insert(&self, content: &str) -> Result<()> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        self.conn.execute(
            "DELETE FROM history WHERE content = ?1",
            [content],
        )?;
        self.conn.execute(
            "INSERT INTO history (content) VALUES (?1)",
            [content],
        )?;

        self.prune()?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, content, copied_at FROM history ORDER BY copied_at DESC, id DESC")?;
        let entries = stmt
            .query_map([], |row| {
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    content: row.get(1)?,
                    copied_at: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    pub fn search(&self, query: &str) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content, copied_at FROM history \
             WHERE content LIKE '%' || ?1 || '%' COLLATE NOCASE \
             ORDER BY copied_at DESC, id DESC",
        )?;
        let entries = stmt
            .query_map([query], |row| {
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    content: row.get(1)?,
                    copied_at: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_all(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    fn prune(&self) -> Result<()> {
        self.conn.execute(
            "DELETE FROM history WHERE id IN (
                SELECT id FROM history ORDER BY copied_at DESC, id DESC LIMIT -1 OFFSET ?1
            )",
            [MAX_ENTRIES],
        )?;
        Ok(())
    }
}

pub type SharedStorage = Arc<Mutex<Storage>>;

pub fn shared_storage() -> Result<SharedStorage> {
    Ok(Arc::new(Mutex::new(Storage::new()?)))
}

pub fn shared_storage_from(path: PathBuf) -> Result<SharedStorage> {
    Ok(Arc::new(Mutex::new(Storage::open(path)?)))
}
