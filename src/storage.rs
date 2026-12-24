use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use cosmic::iced::widget::image::Handle;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::content::{Clip, Kind};
use crate::image_clip::{decode_thumbnail, known_mime, ImageData};

const MAX_ENTRIES: i64 = 200;
/// Images are large, so fewer of them are kept.
const MAX_IMAGES: i64 = 30;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub id: i64,
    pub kind: Kind,
    pub content: String,
    pub copied_at: String,
    /// Thumbnail of an image entry. The full image stays in the database
    /// until the entry is used; see [`Storage::clip`].
    pub thumb: Option<Handle>,
}

impl HistoryEntry {
    pub fn label(&self, max_chars: usize) -> String {
        Clip { kind: self.kind, content: self.content.clone(), image: None }.label(max_chars)
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let thumb: Option<Vec<u8>> = row.get(4)?;
        Ok(Self {
            id: row.get(0)?,
            content: row.get(1)?,
            copied_at: row.get(2)?,
            kind: Kind::from_db(&row.get::<_, String>(3)?),
            thumb: thumb
                .and_then(|t| decode_thumbnail(&t))
                .map(|t| Handle::from_rgba(t.width, t.height, t.rgba)),
        })
    }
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

        // v0.2: entries can be file lists, not only text.
        let has_kind = conn
            .prepare("SELECT 1 FROM pragma_table_info('history') WHERE name = 'kind'")?
            .exists([])?;
        if !has_kind {
            conn.execute_batch("ALTER TABLE history ADD COLUMN kind TEXT NOT NULL DEFAULT 'text';")
                .context("failed to migrate database schema")?;
        }

        // Entries can be images.
        let has_data = conn
            .prepare("SELECT 1 FROM pragma_table_info('history') WHERE name = 'data'")?
            .exists([])?;
        if !has_data {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE history ADD COLUMN mime TEXT;
                 ALTER TABLE history ADD COLUMN thumb BLOB;
                 ALTER TABLE history ADD COLUMN data BLOB;
                 COMMIT;",
            )
            .context("failed to migrate database schema")?;
        }

        // Re-apply permissions after schema creation (SQLite may recreate the file)
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600)).ok();

        Ok(Self { conn })
    }

    pub fn db_path() -> Result<PathBuf> {
        let data_dir = dirs::data_dir().context("could not determine data directory")?;
        Ok(data_dir.join("cosmic-clipboard").join("history.db"))
    }

    /// Insert a text entry.
    pub fn insert(&self, content: &str) -> Result<()> {
        self.insert_clip(&Clip::text(content))
    }

    pub fn insert_clip(&self, clip: &Clip) -> Result<()> {
        if clip.content.trim().is_empty() {
            return Ok(());
        }
        let kind = clip.kind.as_str();

        if let Some(image) = &clip.image {
            // The length is compared first: it is known without reading the blob.
            self.conn.execute(
                "DELETE FROM history WHERE kind = ?1 AND length(data) = ?2 AND data = ?3",
                params![kind, image.bytes.len() as i64, &image.bytes[..]],
            )?;
            self.conn.execute(
                "INSERT INTO history (content, kind, mime, thumb, data) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![clip.content, kind, image.mime, &image.thumb[..], &image.bytes[..]],
            )?;
            return self.prune();
        }

        self.conn.execute(
            "DELETE FROM history WHERE content = ?1 AND kind = ?2",
            [clip.content.as_str(), kind],
        )?;
        self.conn.execute(
            "INSERT INTO history (content, kind) VALUES (?1, ?2)",
            [clip.content.as_str(), kind],
        )?;

        self.prune()?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, content, copied_at, kind, thumb FROM history ORDER BY copied_at DESC, id DESC")?;
        let entries = stmt
            .query_map([], HistoryEntry::from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    pub fn search(&self, query: &str) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content, copied_at, kind, thumb FROM history \
             WHERE content LIKE '%' || ?1 || '%' COLLATE NOCASE \
             ORDER BY copied_at DESC, id DESC",
        )?;
        let entries = stmt
            .query_map([query], HistoryEntry::from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    /// The full entry, including the image data that `list` leaves out.
    pub fn clip(&self, id: i64) -> Result<Option<Clip>> {
        let row = self
            .conn
            .query_row(
                "SELECT kind, content, mime, thumb, data FROM history WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        Kind::from_db(&row.get::<_, String>(0)?),
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<Vec<u8>>>(3)?,
                        row.get::<_, Option<Vec<u8>>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((kind, content, mime, thumb, data)) = row else {
            return Ok(None);
        };
        let image = match (mime.as_deref().and_then(known_mime), data) {
            (Some(mime), Some(data)) => Some(ImageData {
                mime,
                bytes: data.into(),
                thumb: thumb.unwrap_or_default().into(),
            }),
            _ => None,
        };
        if kind == Kind::Image && image.is_none() {
            anyhow::bail!("image entry {id} has no usable data");
        }
        Ok(Some(Clip { kind, content, image }))
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_all(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        // Images can take hundreds of MB; give the space back.
        self.conn.execute_batch("VACUUM")?;
        Ok(())
    }

    fn prune(&self) -> Result<()> {
        self.conn.execute(
            "DELETE FROM history WHERE id IN (
                SELECT id FROM history WHERE kind = 'image'
                ORDER BY copied_at DESC, id DESC LIMIT -1 OFFSET ?1
            )",
            [MAX_IMAGES],
        )?;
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
