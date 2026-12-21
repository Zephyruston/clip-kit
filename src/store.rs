//! SQLite history storage and image/thumbnail persistence.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::DynamicImage;
use image::imageops::FilterType;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::content::{
    Content, ContentError, ImageMime, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, decode_image_checked,
    validate_image_header,
};

pub const MAX_ITEMS: usize = 500;
pub const MAX_THUMB_DIM: u32 = 320;
const SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT_MS: u64 = 2_000;
const STALE_TMP_AGE: Duration = Duration::from_secs(3_600);

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static LAST_NOW_MS: AtomicI64 = AtomicI64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Text,
    Image,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }

    fn from_db(value: &str) -> Result<Self, StoreError> {
        match value {
            "text" => Ok(Self::Text),
            "image" => Ok(Self::Image),
            other => Err(StoreError::InvalidKind(other.to_owned())),
        }
    }
}

/// History entry projection. `Debug` is redacted and never prints clipboard text.
#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub kind: ItemKind,
    pub text: String,
    pub image_path: String,
    pub thumb_path: String,
    pub width: u32,
    pub height: u32,
    pub size: u64,
    pub created_at_ms: i64,
    pub pinned: bool,
}

pub type ItemView = Item;

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("text_chars", &self.text.chars().count())
            .field("has_image", &!self.image_path.is_empty())
            .field("has_thumb", &!self.thumb_path.is_empty())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("size", &self.size)
            .field("created_at_ms", &self.created_at_ms)
            .field("pinned", &self.pinned)
            .finish()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    New,
    MovedTop,
    Suppressed,
}

/// Storage errors. Never contain clipboard payloads.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("data directory is unavailable")]
    NoDataDir,
    #[error("data path is not a private directory")]
    UnsafePath,
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    InvalidContent(#[from] ContentError),
    #[error("unsupported schema version {0}")]
    UnsupportedSchema(i64),
    #[error("invalid item kind in database")]
    InvalidKind(String),
    #[error("invalid row data: {0}")]
    InvalidRowData(String),
    #[error("item {0} not found")]
    NotFound(i64),
    #[error("content for item {0} is missing")]
    ContentMissing(i64),
    #[error("content for item {0} is corrupt")]
    ContentCorrupt(i64),
    #[error("image processing failed: {0}")]
    ImageProcessing(String),
}

pub struct Store {
    conn: Connection,
    dir: PathBuf,
}

impl Store {
    /// Open the default data directory (`$XDG_DATA_HOME/clip-kit`).
    pub fn open_default() -> Result<Self, StoreError> {
        let base = dirs::data_dir().ok_or(StoreError::NoDataDir)?;
        Self::open_at(base.join("clip-kit"))
    }

    /// Open (and initialize) a store in a specific data directory.
    pub fn open_at(data_dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let dir = data_dir.as_ref().to_path_buf();
        ensure_private_dir(&dir)?;
        ensure_private_dir(&dir.join("images"))?;
        let db_path = dir.join("history.db");
        // Pre-create with 0600 so SQLite never creates the database with default umask.
        precreate_private_file(&db_path)?;
        secure_paths(&dir)?;

        let mut conn = Connection::open(&db_path)?;
        conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        match version {
            0 => {
                configure_connection(&conn)?;
                migrate(&mut conn)?;
            }
            SCHEMA_VERSION => configure_connection(&conn)?,
            other => {
                secure_paths(&dir)?;
                return Err(StoreError::UnsupportedSchema(other));
            }
        }
        secure_paths(&dir)?;

        let store = Self { conn, dir };
        cleanup_stale_tmp_files(&store.dir.join("images"));
        store.cleanup_orphans();
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Insert content, deduplicating by SHA-256 hash and enforcing the item limit.
    pub fn insert(&mut self, content: &Content) -> Result<InsertOutcome, StoreError> {
        let hash = content.hash();
        self.insert_with_hash(content, hash)
    }

    /// Insert using a hash already computed by the worker.
    pub(crate) fn insert_with_hash(
        &mut self,
        content: &Content,
        hash: [u8; 32],
    ) -> Result<InsertOutcome, StoreError> {
        // Defensive normalization/validation even if a caller built `Content` directly.
        let (kind, text, size) = match content {
            Content::Text(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.len() > MAX_TEXT_BYTES {
                    log_suppressed(content, "invalid_text");
                    return Ok(InsertOutcome::Suppressed);
                }
                (ItemKind::Text, trimmed.to_owned(), trimmed.len() as u64)
            }
            Content::Image { mime, bytes } => {
                if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
                    log_suppressed(content, "invalid_image_size");
                    return Ok(InsertOutcome::Suppressed);
                }
                if let Err(error) = validate_image_header(*mime, bytes) {
                    log_suppressed_with_reason(content, "invalid_image_header", &error);
                    return Ok(InsertOutcome::Suppressed);
                }
                (ItemKind::Image, String::new(), bytes.len() as u64)
            }
        };

        let dir = self.dir.clone();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let max_created: i64 = tx.query_row(
            "SELECT COALESCE(MAX(created_at), 0) FROM items",
            [],
            |row| row.get(0),
        )?;
        // Timestamp is monotonic both in-process and across restarts/clock rollback.
        let now = now_ms().max(max_created.saturating_add(1));

        let existing: Option<i64> = tx
            .query_row("SELECT id FROM items WHERE hash = ?1", [&hash[..]], |row| {
                row.get(0)
            })
            .optional()?;
        if let Some(existing_id) = existing {
            let top: Option<i64> = tx
                .query_row(
                    "SELECT id FROM items ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            let was_top = top == Some(existing_id);
            tx.execute(
                "UPDATE items SET created_at = ?1 WHERE id = ?2",
                params![now, existing_id],
            )?;
            tx.commit()?;
            return Ok(if was_top {
                InsertOutcome::Suppressed
            } else {
                InsertOutcome::MovedTop
            });
        }

        let image_info = match content {
            Content::Text(_) => None,
            Content::Image { mime, bytes } => {
                let decoded = match decode_image_checked(*mime, bytes) {
                    Ok(image) => image,
                    Err(error) => {
                        log_suppressed_with_reason(content, "invalid_image_decode", &error);
                        // Dropping `tx` rolls back.
                        return Ok(InsertOutcome::Suppressed);
                    }
                };
                Some(persist_image_files(&dir, &hash, *mime, decoded, bytes)?)
            }
        };

        let (survived, removed) =
            match insert_row_in_tx(tx, kind, &hash, &text, image_info.as_ref(), size, now) {
                Ok(result) => result,
                Err(error) => {
                    if let Some((_, _, image_path, thumb_path)) = &image_info {
                        remove_owned_file(&dir, image_path);
                        remove_owned_file(&dir, thumb_path);
                    }
                    return Err(error);
                }
            };

        for (image_path, thumb_path) in removed {
            remove_owned_file(&dir, &image_path);
            remove_owned_file(&dir, &thumb_path);
        }
        self.cleanup_orphans();
        if survived {
            Ok(InsertOutcome::New)
        } else {
            log_suppressed(content, "pinned_capacity");
            Ok(InsertOutcome::Suppressed)
        }
    }

    pub fn list(&self, limit: usize) -> Result<Vec<Item>, StoreError> {
        let limit = limit.min(MAX_ITEMS) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, text, image_path, thumb_path, width, height, size, created_at, pinned
             FROM items
             ORDER BY pinned DESC, created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
            ))
        })?;
        let mut items = Vec::new();
        for row in rows {
            let (id, kind, text, image_path, thumb_path, width, height, size, created_at, pinned) =
                row?;
            items.push(Item {
                id,
                kind: ItemKind::from_db(&kind)?,
                text,
                image_path,
                thumb_path,
                width: u32::try_from(width)
                    .map_err(|_| StoreError::InvalidRowData("width".to_owned()))?,
                height: u32::try_from(height)
                    .map_err(|_| StoreError::InvalidRowData("height".to_owned()))?,
                size: u64::try_from(size)
                    .map_err(|_| StoreError::InvalidRowData("size".to_owned()))?,
                created_at_ms: created_at,
                pinned: pinned != 0,
            });
        }
        Ok(items)
    }

    pub fn content(&self, id: i64) -> Result<Content, StoreError> {
        let row: Option<(String, Vec<u8>, String, String)> = self
            .conn
            .query_row(
                "SELECT kind, hash, text, image_path FROM items WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let (kind, hash_bytes, text, image_path) = row.ok_or(StoreError::NotFound(id))?;
        if hash_bytes.len() != 32 {
            return Err(StoreError::ContentCorrupt(id));
        }
        let mut stored_hash = [0u8; 32];
        stored_hash.copy_from_slice(&hash_bytes);

        match ItemKind::from_db(&kind)? {
            ItemKind::Text => {
                let content = Content::text(&text).map_err(|_| StoreError::ContentCorrupt(id))?;
                if content.hash() != stored_hash {
                    return Err(StoreError::ContentCorrupt(id));
                }
                Ok(content)
            }
            ItemKind::Image => {
                if !is_valid_rel_image_path(&image_path) {
                    return Err(StoreError::ContentCorrupt(id));
                }
                let path = self.dir.join(&image_path);
                let file = match OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(&path)
                {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        return Err(StoreError::ContentMissing(id));
                    }
                    Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                        return Err(StoreError::ContentCorrupt(id));
                    }
                    Err(error) => return Err(StoreError::Io(error)),
                };
                let metadata = file.metadata()?;
                if !metadata.file_type().is_file() || metadata.len() > MAX_IMAGE_BYTES as u64 {
                    return Err(StoreError::ContentCorrupt(id));
                }
                let mut bytes = Vec::new();
                file.take(MAX_IMAGE_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 != metadata.len() || bytes.len() > MAX_IMAGE_BYTES {
                    return Err(StoreError::ContentCorrupt(id));
                }
                let mime = if image_path.ends_with(".jpg") {
                    ImageMime::Jpeg
                } else if image_path.ends_with(".png") {
                    ImageMime::Png
                } else {
                    return Err(StoreError::ContentCorrupt(id));
                };
                if Sha256::digest(&bytes).as_slice() != stored_hash {
                    return Err(StoreError::ContentCorrupt(id));
                }
                // The body was fully decoded when inserted; the stored hash proves
                // the bytes are unchanged. Re-validate only the header/pixel limit.
                validate_image_header(mime, &bytes).map_err(|_| StoreError::ContentCorrupt(id))?;
                Ok(Content::image_trusted(mime, bytes))
            }
        }
    }

    pub fn delete(&mut self, id: i64) -> Result<(), StoreError> {
        let paths: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT image_path, thumb_path FROM items WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (image_path, thumb_path) = paths.ok_or(StoreError::NotFound(id))?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM items WHERE id = ?1", [id])?;
        tx.commit()?;
        remove_owned_file(&self.dir, &image_path);
        remove_owned_file(&self.dir, &thumb_path);
        self.cleanup_orphans();
        Ok(())
    }

    pub fn clear_unpinned(&mut self, kind: Option<ItemKind>) -> Result<usize, StoreError> {
        let kind = kind.map(ItemKind::as_str);
        let paths: Vec<(String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT image_path, thumb_path FROM items
                 WHERE pinned = 0 AND (?1 IS NULL OR kind = ?1)",
            )?;
            let rows = stmt.query_map(params![kind], |row| Ok((row.get(0)?, row.get(1)?)))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };
        let tx = self.conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM items WHERE pinned = 0 AND (?1 IS NULL OR kind = ?1)",
            params![kind],
        )?;
        tx.commit()?;
        for (image_path, thumb_path) in paths {
            remove_owned_file(&self.dir, &image_path);
            remove_owned_file(&self.dir, &thumb_path);
        }
        self.cleanup_orphans();
        Ok(removed)
    }

    pub fn delete_many(&mut self, ids: &[i64]) -> Result<usize, StoreError> {
        let mut seen = HashSet::new();
        let unique: Vec<i64> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
        if unique.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut paths = Vec::with_capacity(unique.len());
        {
            let mut lookup =
                tx.prepare("SELECT image_path, thumb_path FROM items WHERE id = ?1")?;
            let mut remove = tx.prepare("DELETE FROM items WHERE id = ?1")?;
            for &id in &unique {
                let pair: Option<(String, String)> = lookup
                    .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()?;
                let Some(pair) = pair else {
                    return Err(StoreError::NotFound(id));
                };
                remove.execute([id])?;
                paths.push(pair);
            }
        }
        tx.commit()?;
        for (image_path, thumb_path) in paths {
            remove_owned_file(&self.dir, &image_path);
            remove_owned_file(&self.dir, &thumb_path);
        }
        self.cleanup_orphans();
        Ok(unique.len())
    }

    pub fn set_pinned(&mut self, id: i64, pinned: bool) -> Result<(), StoreError> {
        let affected = self.conn.execute(
            "UPDATE items SET pinned = ?1 WHERE id = ?2",
            params![i64::from(pinned), id],
        )?;
        if affected == 0 {
            return Err(StoreError::NotFound(id));
        }
        Ok(())
    }

    fn referenced_image_paths(&self) -> Result<HashSet<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT image_path, thumb_path FROM items")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut referenced = HashSet::new();
        for row in rows {
            let (image_path, thumb_path) = row?;
            if !image_path.is_empty() {
                referenced.insert(image_path);
            }
            if !thumb_path.is_empty() {
                referenced.insert(thumb_path);
            }
        }
        Ok(referenced)
    }

    fn cleanup_orphans(&self) {
        // Never delete anything unless the complete referenced set was read successfully.
        let referenced = match self.referenced_image_paths() {
            Ok(referenced) => referenced,
            Err(error) => {
                tracing::warn!(event = "store_orphan_query_failed", error = %error);
                return;
            }
        };

        let images_dir = self.dir.join("images");
        cleanup_stale_tmp_files(&images_dir);
        let entries = match fs::read_dir(&images_dir) {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(event = "store_orphan_scan_failed", error = %error);
                return;
            }
        };
        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            if !file_type.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_owned_image_name(&name) {
                continue;
            }
            let rel = format!("images/{name}");
            if !referenced.contains(&rel)
                && let Err(error) = fs::remove_file(entry.path())
            {
                tracing::warn!(event = "store_orphan_remove_failed", error = %error);
            }
        }
    }
}

fn configure_connection(conn: &Connection) -> Result<(), StoreError> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn insert_row_in_tx(
    tx: rusqlite::Transaction<'_>,
    kind: ItemKind,
    hash: &[u8; 32],
    text: &str,
    image_info: Option<&(u32, u32, String, String)>,
    size: u64,
    now: i64,
) -> Result<(bool, Vec<(String, String)>), StoreError> {
    let (width, height, image_path, thumb_path) = match image_info {
        Some((width, height, image_path, thumb_path)) => {
            (*width, *height, image_path.as_str(), thumb_path.as_str())
        }
        None => (0, 0, "", ""),
    };
    tx.execute(
        "INSERT INTO items(kind, hash, text, image_path, thumb_path, width, height, size, created_at, pinned)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
        params![
            kind.as_str(),
            &hash[..],
            text,
            image_path,
            thumb_path,
            i64::from(width),
            i64::from(height),
            size as i64,
            now,
        ],
    )?;
    let new_id = tx.last_insert_rowid();
    let removed: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT image_path, thumb_path FROM items
             WHERE pinned = 0 AND id NOT IN (
                 SELECT id FROM items ORDER BY pinned DESC, created_at DESC, id DESC LIMIT ?1
             )",
        )?;
        let rows = stmt.query_map([MAX_ITEMS as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };
    tx.execute(
        "DELETE FROM items
         WHERE pinned = 0 AND id NOT IN (
             SELECT id FROM items ORDER BY pinned DESC, created_at DESC, id DESC LIMIT ?1
         )",
        [MAX_ITEMS as i64],
    )?;
    let survived: i64 = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)",
        [new_id],
        |row| row.get(0),
    )?;
    tx.commit()?;
    Ok((survived != 0, removed))
}

fn persist_image_files(
    dir: &Path,
    hash: &[u8; 32],
    mime: ImageMime,
    image: DynamicImage,
    original_bytes: &[u8],
) -> Result<(u32, u32, String, String), StoreError> {
    let width = image.width();
    let height = image.height();
    let hex = hex_encode(hash);
    let ext = mime.extension();
    let rel_path = format!("images/{hex}.{ext}");
    let thumb_rel = format!("images/{hex}.thumb.png");

    write_file_atomic(dir, &rel_path, original_bytes)?;
    let thumb = if width.max(height) > MAX_THUMB_DIM {
        image.resize(MAX_THUMB_DIM, MAX_THUMB_DIM, FilterType::Triangle)
    } else {
        image
    };
    let mut thumb_bytes = Vec::new();
    if let Err(error) = thumb.write_to(&mut Cursor::new(&mut thumb_bytes), image::ImageFormat::Png)
    {
        remove_owned_file(dir, &rel_path);
        return Err(StoreError::ImageProcessing(error.to_string()));
    }
    if let Err(error) = write_file_atomic(dir, &thumb_rel, &thumb_bytes) {
        remove_owned_file(dir, &rel_path);
        return Err(error);
    }
    Ok((width, height, rel_path, thumb_rel))
}

fn write_file_atomic(dir: &Path, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError> {
    if !is_valid_rel_image_path(rel_path) {
        return Err(StoreError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid relative image path",
        )));
    }
    let final_path = dir.join(rel_path);
    let parent = final_path
        .parent()
        .ok_or_else(|| StoreError::Io(io::Error::new(io::ErrorKind::InvalidInput, "no parent")))?;
    let file_name = final_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            StoreError::Io(io::Error::new(io::ErrorKind::InvalidInput, "no file name"))
        })?;
    let counter = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".tmp-{}-{counter}-{file_name}", std::process::id()));

    let mut renamed = false;
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp_path, &final_path)?;
        renamed = true;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
        if renamed {
            let _ = fs::remove_file(&final_path);
        }
    }
    result.map_err(StoreError::Io)
}

fn remove_owned_file(dir: &Path, rel_path: &str) {
    if rel_path.is_empty()
        || !is_valid_rel_image_path(rel_path)
        || !Path::new(rel_path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_owned_image_name)
    {
        return;
    }
    match fs::remove_file(dir.join(rel_path)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(event = "store_cleanup_failed", error = %error);
        }
    }
}

fn cleanup_stale_tmp_files(images_dir: &Path) {
    let entries = match fs::read_dir(images_dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(".tmp-") {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE_TMP_AGE);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS items (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL CHECK (kind IN ('text','image')),
            hash BLOB NOT NULL UNIQUE,
            text TEXT NOT NULL DEFAULT '',
            image_path TEXT NOT NULL DEFAULT '',
            thumb_path TEXT NOT NULL DEFAULT '',
            width INTEGER NOT NULL DEFAULT 0,
            height INTEGER NOT NULL DEFAULT 0,
            size INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0,1))
        );
        CREATE INDEX IF NOT EXISTS idx_items_order
            ON items(pinned DESC, created_at DESC, id DESC);
        "#,
    )?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn ensure_private_dir(path: &Path) -> Result<(), StoreError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_dir() {
                return Err(StoreError::UnsafePath);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().recursive(true).mode(0o700).create(path)?;
            let metadata = fs::symlink_metadata(path)?;
            if !metadata.file_type().is_dir() {
                return Err(StoreError::UnsafePath);
            }
        }
        Err(error) => return Err(StoreError::Io(error)),
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn precreate_private_file(path: &Path) -> Result<(), StoreError> {
    let file = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::UnsafePath);
        }
        Err(error) => return Err(StoreError::Io(error)),
    };
    if !file.metadata()?.file_type().is_file() {
        return Err(StoreError::UnsafePath);
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn secure_paths(dir: &Path) -> Result<(), StoreError> {
    ensure_private_dir(dir)?;
    ensure_private_dir(&dir.join("images"))?;
    for name in ["history.db", "history.db-wal", "history.db-shm"] {
        secure_private_file(&dir.join(name), 0o600)?;
    }
    Ok(())
}

fn secure_private_file(path: &Path, mode: u32) -> Result<(), StoreError> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::UnsafePath);
        }
        Err(error) => return Err(StoreError::Io(error)),
    };
    if !file.metadata()?.file_type().is_file() {
        return Err(StoreError::UnsafePath);
    }
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn now_ms() -> i64 {
    let system = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    // Monotonic per process so re-inserting an item within the same millisecond
    // still moves it to the top of the ordering.
    loop {
        let last = LAST_NOW_MS.load(Ordering::Relaxed);
        let next = system.max(last.saturating_add(1));
        if LAST_NOW_MS
            .compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return next;
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn is_valid_rel_image_path(rel_path: &str) -> bool {
    let path = Path::new(rel_path);
    let mut components = path.components();
    matches!(
        components.next(),
        Some(Component::Normal(part)) if part == "images"
    ) && matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
}

fn is_owned_image_name(name: &str) -> bool {
    if name.len() < 68 || !name.is_char_boundary(64) {
        return false;
    }
    let (hash_part, suffix) = name.split_at(64);
    if !hash_part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    matches!(suffix, ".png" | ".jpg" | ".thumb.png")
}

fn log_suppressed(content: &Content, reason: &'static str) {
    match content {
        Content::Text(text) => {
            tracing::debug!(
                event = "capture",
                kind = "text",
                chars = text.trim().chars().count(),
                outcome = "suppressed",
                reason
            );
        }
        Content::Image { bytes, mime } => {
            tracing::debug!(
                event = "capture",
                kind = "image",
                mime = mime.as_str(),
                bytes = bytes.len(),
                outcome = "suppressed",
                reason
            );
        }
    }
}

fn log_suppressed_with_reason(content: &Content, reason: &'static str, error: &ContentError) {
    match content {
        Content::Text(text) => {
            tracing::debug!(
                event = "capture",
                kind = "text",
                chars = text.trim().chars().count(),
                outcome = "suppressed",
                reason,
                error = %error
            );
        }
        Content::Image { bytes, mime } => {
            tracing::debug!(
                event = "capture",
                kind = "image",
                mime = mime.as_str(),
                bytes = bytes.len(),
                outcome = "suppressed",
                reason,
                error = %error
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use tempfile::TempDir;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba([10, 200, 30, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode png");
        out
    }

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = RgbImage::from_pixel(width, height, Rgb([10, 200, 30]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
            .expect("encode jpeg");
        out
    }

    fn open_store() -> (TempDir, Store) {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = Store::open_at(temp.path().join("clip-kit")).expect("open store");
        (temp, store)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn open_sets_private_permissions_and_schema() {
        let (temp, mut store) = open_store();
        let dir = temp.path().join("clip-kit");
        store.insert(&Content::text("hello").unwrap()).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("images")), 0o700);
        for name in ["history.db", "history.db-wal", "history.db-shm"] {
            let path = dir.join(name);
            if path.exists() {
                assert_eq!(mode(&path), 0o600, "{name} must be 0600");
            }
        }
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let journal: String = store
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal.to_ascii_lowercase(), "wal");
        let table_count: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'items'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table_count, 1);
    }

    #[test]
    fn rejects_symlinked_data_and_images_directories() {
        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();

        let linked_root = temp.path().join("clip-kit-link");
        std::os::unix::fs::symlink(&outside, &linked_root).unwrap();
        assert!(matches!(
            Store::open_at(&linked_root),
            Err(StoreError::UnsafePath)
        ));
        assert_eq!(mode(&outside), 0o755);

        let dir = temp.path().join("clip-kit");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("images")).unwrap();
        assert!(matches!(Store::open_at(&dir), Err(StoreError::UnsafePath)));
        assert_eq!(mode(&outside), 0o755);
    }

    #[test]
    fn rejects_symlinked_database_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("clip-kit");
        fs::create_dir(&dir).unwrap();
        let outside = temp.path().join("outside.db");
        fs::write(&outside, b"keep").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("history.db")).unwrap();
        assert!(matches!(Store::open_at(&dir), Err(StoreError::UnsafePath)));
        assert_eq!(fs::read(&outside).unwrap(), b"keep");
    }

    #[test]
    fn content_reads_images_without_following_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("clip-kit");
        let mut store = Store::open_at(&dir).unwrap();
        let bytes = png(4, 4);
        store
            .insert(&Content::image("image/png", bytes.clone()).unwrap())
            .unwrap();
        let item = store.list(10).unwrap().remove(0);
        let image_path = dir.join(&item.image_path);
        let outside = temp.path().join("outside.png");
        fs::write(&outside, &bytes).unwrap();
        fs::remove_file(&image_path).unwrap();
        std::os::unix::fs::symlink(&outside, &image_path).unwrap();
        assert!(matches!(
            store.content(item.id),
            Err(StoreError::ContentCorrupt(id)) if id == item.id
        ));
        assert_eq!(fs::read(&outside).unwrap(), bytes);
    }

    #[test]
    fn unsupported_schema_version_is_rejected_and_secured() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("clip-kit");
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("history.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            Store::open_at(&dir),
            Err(StoreError::UnsupportedSchema(99))
        ));
        assert_eq!(mode(&db_path), 0o600);
    }

    #[test]
    fn insert_dedupe_and_move_to_top() {
        let (_temp, mut store) = open_store();
        let a = Content::text("alpha").unwrap();
        let b = Content::text("bravo").unwrap();
        assert_eq!(store.insert(&a).unwrap(), InsertOutcome::New);
        assert_eq!(store.insert(&a).unwrap(), InsertOutcome::Suppressed);
        let first_created = store.list(10).unwrap()[0].created_at_ms;
        assert_eq!(store.insert(&b).unwrap(), InsertOutcome::New);
        assert_eq!(store.insert(&a).unwrap(), InsertOutcome::MovedTop);
        let items = store.list(MAX_ITEMS).unwrap();
        let texts: Vec<&str> = items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, vec!["alpha", "bravo"]);
        assert!(items[0].created_at_ms > first_created);

        // Re-inserting the current top updates its timestamp but stays Suppressed.
        let top_before = items[0].created_at_ms;
        assert_eq!(store.insert(&a).unwrap(), InsertOutcome::Suppressed);
        let items = store.list(MAX_ITEMS).unwrap();
        assert_eq!(items[0].text, "alpha");
        assert!(items[0].created_at_ms > top_before);
    }

    #[test]
    fn pinned_items_sort_first_and_survive_eviction() {
        let (_temp, mut store) = open_store();
        let first = Content::text("first").unwrap();
        store.insert(&first).unwrap();
        let first_id = store.list(10).unwrap()[0].id;
        store.set_pinned(first_id, true).unwrap();

        for index in 0..(MAX_ITEMS + 10) {
            let content = Content::text(&format!("item-{index}")).unwrap();
            store.insert(&content).unwrap();
        }
        let items = store.list(MAX_ITEMS + 100).unwrap();
        assert_eq!(items.len(), MAX_ITEMS);
        assert_eq!(items[0].id, first_id);
        assert!(items[0].pinned);
        assert_eq!(items[0].text, "first");
        assert!(items[1].text.starts_with("item-"));
        assert!(items.iter().all(|item| item.text != "item-0"));
        // Re-inserting an unpinned duplicate while a pinned item is first moves it to top among unpinned.
        let dup = Content::text("item-505").unwrap();
        assert_eq!(store.insert(&dup).unwrap(), InsertOutcome::MovedTop);
        let items = store.list(MAX_ITEMS).unwrap();
        assert_eq!(items[0].id, first_id);
        assert_eq!(items[1].text, "item-505");
        assert!(!items[1].pinned);
    }

    #[test]
    fn full_pinned_capacity_suppresses_new_items() {
        let (_temp, mut store) = open_store();
        for index in 0..MAX_ITEMS {
            let content = Content::text(&format!("pinned-{index}")).unwrap();
            store.insert(&content).unwrap();
        }
        let items = store.list(MAX_ITEMS).unwrap();
        for item in &items {
            store.set_pinned(item.id, true).unwrap();
        }
        let new_text = Content::text("overflow-text").unwrap();
        assert_eq!(store.insert(&new_text).unwrap(), InsertOutcome::Suppressed);
        let items = store.list(MAX_ITEMS).unwrap();
        assert!(items.iter().all(|item| item.text != "overflow-text"));

        let img = Content::image("image/png", png(4, 4)).unwrap();
        assert_eq!(store.insert(&img).unwrap(), InsertOutcome::Suppressed);
        assert!(
            fs::read_dir(store.dir().join("images"))
                .unwrap()
                .flatten()
                .all(|entry| !entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        );
    }

    #[test]
    fn eviction_removes_orphaned_image_files() {
        let (_temp, mut store) = open_store();
        let png_bytes = png(8, 8);
        let img = Content::image("image/png", png_bytes.clone()).unwrap();
        store.insert(&img).unwrap();
        let item = store.list(10).unwrap().remove(0);
        let image_file = store.dir().join(&item.image_path);
        let thumb_file = store.dir().join(&item.thumb_path);
        assert!(image_file.exists());
        assert!(thumb_file.exists());
        assert_eq!(mode(&image_file), 0o600);
        assert_eq!(mode(&thumb_file), 0o600);

        // Re-insert the same image: dedupe, files remain.
        assert_eq!(store.insert(&img).unwrap(), InsertOutcome::Suppressed);
        assert!(image_file.exists());

        for index in 0..MAX_ITEMS {
            let text = Content::text(&format!("filler-{index}")).unwrap();
            store.insert(&text).unwrap();
        }
        let items = store.list(MAX_ITEMS).unwrap();
        assert!(!items.iter().any(|item| item.kind == ItemKind::Image));
        assert!(!image_file.exists());
        assert!(!thumb_file.exists());
    }

    #[test]
    fn image_thumbnail_and_content_roundtrip() {
        let (_temp, mut store) = open_store();
        let original = png(800, 400);
        let content = Content::image("image/png", original.clone()).unwrap();
        assert_eq!(store.insert(&content).unwrap(), InsertOutcome::New);
        let item = store.list(10).unwrap().remove(0);
        assert_eq!(item.kind, ItemKind::Image);
        assert_eq!((item.width, item.height), (800, 400));
        assert_eq!(item.size, original.len() as u64);
        let thumb_bytes = fs::read(store.dir().join(&item.thumb_path)).unwrap();
        let thumb = image::load_from_memory(&thumb_bytes).unwrap();
        assert_eq!(thumb.width().max(thumb.height()), MAX_THUMB_DIM);
        assert_eq!(thumb.width(), 320);
        assert_eq!(thumb.height(), 160);

        let loaded = store.content(item.id).unwrap();
        match loaded {
            Content::Image { mime, bytes } => {
                assert_eq!(mime, ImageMime::Png);
                assert_eq!(bytes, original);
            }
            other => panic!("unexpected content: {other:?}"),
        }

        let jpeg_bytes = jpeg(12, 10);
        let jpeg_content = Content::image("image/jpeg", jpeg_bytes.clone()).unwrap();
        assert_eq!(store.insert(&jpeg_content).unwrap(), InsertOutcome::New);
        let jpeg_item = store
            .list(10)
            .unwrap()
            .into_iter()
            .find(|item| item.kind == ItemKind::Image && item.width == 12)
            .unwrap();
        assert!(jpeg_item.image_path.ends_with(".jpg"));
        match store.content(jpeg_item.id).unwrap() {
            Content::Image { mime, bytes } => {
                assert_eq!(mime, ImageMime::Jpeg);
                assert_eq!(bytes, jpeg_bytes);
            }
            other => panic!("unexpected content: {other:?}"),
        }
    }

    #[test]
    fn corrupt_and_directly_constructed_content_is_suppressed() {
        let (_temp, mut store) = open_store();
        assert!(matches!(
            Content::image("image/png", b"broken".to_vec()),
            Err(ContentError::InvalidImage(_))
        ));
        // Valid header with truncated body: Content construction succeeds, store rejects it.
        let full = png(4, 4);
        let truncated = Content::Image {
            mime: ImageMime::Png,
            bytes: full[..full.len() / 2].to_vec(),
        };
        assert_eq!(store.insert(&truncated).unwrap(), InsertOutcome::Suppressed);
        let bogus = Content::Image {
            mime: ImageMime::Png,
            bytes: b"not-an-image".to_vec(),
        };
        assert_eq!(store.insert(&bogus).unwrap(), InsertOutcome::Suppressed);
        assert!(store.list(10).unwrap().is_empty());

        let padded = Content::Text("  padded text  ".to_owned());
        assert_eq!(store.insert(&padded).unwrap(), InsertOutcome::New);
        let item = store.list(10).unwrap().remove(0);
        assert_eq!(item.text, "padded text");
        assert_eq!(
            store
                .insert(&Content::text("padded text").unwrap())
                .unwrap(),
            InsertOutcome::Suppressed
        );
    }

    #[test]
    fn content_accepts_hash_matching_image_with_undecodable_body() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        let item = store.list(10).unwrap().remove(0);
        let full = png(4, 4);
        let truncated = full[..full.len() / 2].to_vec();
        // Header still parses so Content construction and Store::content succeed,
        // while a full body decode would fail.
        assert!(Content::image("image/png", truncated.clone()).is_ok());
        assert!(decode_image_checked(ImageMime::Png, &truncated).is_err());
        fs::write(store.dir().join(&item.image_path), &truncated).unwrap();
        let digest = Sha256::digest(&truncated);
        store
            .conn
            .execute(
                "UPDATE items SET hash = ?1 WHERE id = ?2",
                params![digest.as_slice(), item.id],
            )
            .unwrap();
        match store.content(item.id).unwrap() {
            Content::Image { mime, bytes } => {
                assert_eq!(mime, ImageMime::Png);
                assert_eq!(bytes, truncated);
            }
            other => panic!("unexpected content: {other:?}"),
        }
    }

    #[test]
    fn delete_clear_and_missing_and_corrupt_errors() {
        let (_temp, mut store) = open_store();
        let text = Content::text("keep").unwrap();
        let img = Content::image("image/png", png(4, 4)).unwrap();
        store.insert(&text).unwrap();
        store.insert(&img).unwrap();
        let items = store.list(10).unwrap();
        let image_item = items
            .iter()
            .find(|item| item.kind == ItemKind::Image)
            .unwrap()
            .clone();
        let text_item = items
            .iter()
            .find(|item| item.kind == ItemKind::Text)
            .unwrap()
            .clone();
        store.set_pinned(text_item.id, true).unwrap();

        let cleared = store.clear_unpinned(None).unwrap();
        assert_eq!(cleared, 1);
        let remaining = store.list(10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, text_item.id);
        assert!(!store.dir().join(&image_item.image_path).exists());

        assert!(matches!(
            store.content(image_item.id),
            Err(StoreError::NotFound(id)) if id == image_item.id
        ));
        assert!(matches!(
            store.delete(image_item.id),
            Err(StoreError::NotFound(id)) if id == image_item.id
        ));
        assert!(matches!(
            store.set_pinned(999_999, true),
            Err(StoreError::NotFound(999_999))
        ));

        // Missing image file on disk surfaces as ContentMissing.
        let img2 = Content::image("image/png", png(6, 6)).unwrap();
        store.insert(&img2).unwrap();
        let image_item2 = store
            .list(10)
            .unwrap()
            .into_iter()
            .find(|item| item.kind == ItemKind::Image)
            .unwrap();
        let image_path2 = store.dir().join(&image_item2.image_path);
        fs::remove_file(&image_path2).unwrap();
        assert!(matches!(
            store.content(image_item2.id),
            Err(StoreError::ContentMissing(id)) if id == image_item2.id
        ));
        // Corrupted image bytes on disk surface as ContentCorrupt.
        fs::write(&image_path2, b"corrupted").unwrap();
        assert!(matches!(
            store.content(image_item2.id),
            Err(StoreError::ContentCorrupt(id)) if id == image_item2.id
        ));
        // Out-of-tree image_path in DB is rejected without reading arbitrary files.
        store
            .conn
            .execute(
                "UPDATE items SET image_path = '../../etc/passwd' WHERE id = ?1",
                [image_item2.id],
            )
            .unwrap();
        assert!(matches!(
            store.content(image_item2.id),
            Err(StoreError::ContentCorrupt(id)) if id == image_item2.id
        ));

        store.delete(image_item2.id).unwrap();
        store.delete(text_item.id).unwrap();
        assert!(store.list(10).unwrap().is_empty());
    }

    #[test]
    fn scoped_clear_and_batch_delete_respect_pinned_and_atomicity() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::text("pinned text").unwrap())
            .unwrap();
        store.insert(&Content::text("plain text").unwrap()).unwrap();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        let items = store.list(10).unwrap();
        let pinned_id = items
            .iter()
            .find(|item| item.text == "pinned text")
            .unwrap()
            .id;
        store.set_pinned(pinned_id, true).unwrap();
        let image_before = items
            .iter()
            .find(|item| item.kind == ItemKind::Image)
            .unwrap()
            .clone();
        store.set_pinned(image_before.id, true).unwrap();

        let cleared = store.clear_unpinned(Some(ItemKind::Text)).unwrap();
        assert_eq!(cleared, 1);
        let remaining = store.list(10).unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|item| item.id == pinned_id));
        assert!(remaining.iter().any(|item| item.id == image_before.id));
        assert!(store.dir().join(&image_before.image_path).exists());

        store
            .insert(&Content::text("plain text 2").unwrap())
            .unwrap();
        store
            .insert(&Content::image("image/png", png(6, 6)).unwrap())
            .unwrap();
        let cleared = store.clear_unpinned(Some(ItemKind::Image)).unwrap();
        assert_eq!(cleared, 1);
        let remaining = store.list(10).unwrap();
        assert_eq!(remaining.len(), 3);
        assert!(remaining.iter().any(|item| item.text == "plain text 2"));

        let text_id = remaining
            .iter()
            .find(|item| item.text == "plain text 2")
            .unwrap()
            .id;
        let image_id = remaining
            .iter()
            .find(|item| item.id == image_before.id)
            .unwrap()
            .id;
        let image_path = remaining
            .iter()
            .find(|item| item.id == image_id)
            .unwrap()
            .image_path
            .clone();
        let missing_id = 9_999_999;
        assert!(matches!(
            store.delete_many(&[text_id, missing_id]),
            Err(StoreError::NotFound(id)) if id == missing_id
        ));
        assert_eq!(store.list(10).unwrap().len(), 3);
        assert_eq!(
            store.delete_many(&[text_id, image_id, image_id]).unwrap(),
            2
        );
        assert!(!store.dir().join(image_path).exists());
        let remaining = store.list(10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, pinned_id);
        assert_eq!(store.delete_many(&[]).unwrap(), 0);
    }

    #[test]
    fn orphan_cleanup_only_removes_owned_unreferenced_files() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        let item = store.list(10).unwrap().remove(0);
        let kept = store.dir().join(&item.image_path);
        let images = store.dir().join("images");
        let orphan_name = format!("{}.png", "a".repeat(64));
        let orphan = images.join(&orphan_name);
        let unrelated = images.join("keep.txt");
        let subdir = images.join("subdir");
        fs::write(&orphan, b"orphan").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        fs::create_dir(&subdir).unwrap();

        store.cleanup_orphans();
        assert!(!orphan.exists());
        assert!(kept.exists());
        assert!(unrelated.exists());
        assert!(subdir.exists());
    }

    #[test]
    fn orphan_cleanup_does_nothing_when_reference_query_fails() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        let item = store.list(10).unwrap().remove(0);
        let kept = store.dir().join(&item.image_path);
        let orphan = store
            .dir()
            .join("images")
            .join(format!("{}.png", "b".repeat(64)));
        fs::write(&orphan, b"orphan").unwrap();
        store.conn.execute_batch("DROP TABLE items").unwrap();

        store.cleanup_orphans();
        assert!(kept.exists());
        assert!(orphan.exists());
    }

    #[test]
    fn stale_tmp_files_are_cleaned_but_fresh_ones_are_kept() {
        let (_temp, store) = open_store();
        let images = store.dir().join("images");
        let stale = images.join(".tmp-1-old");
        let fresh = images.join(".tmp-2-new");
        fs::write(&stale, b"old").unwrap();
        fs::write(&fresh, b"new").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(7_200);
        let file = OpenOptions::new().write(true).open(&stale).unwrap();
        file.set_modified(old_time).unwrap();
        drop(file);
        cleanup_stale_tmp_files(&images);
        assert!(!stale.exists());
        assert!(fresh.exists());
    }

    #[test]
    fn two_stores_do_not_delete_shared_image_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("clip-kit");
        let mut first = Store::open_at(&dir).unwrap();
        let mut second = Store::open_at(&dir).unwrap();
        let image = Content::image("image/png", png(5, 5)).unwrap();
        assert_eq!(first.insert(&image).unwrap(), InsertOutcome::New);
        let item = first.list(10).unwrap().remove(0);
        let path = first.dir().join(&item.image_path);
        assert!(path.exists());
        let outcome = second.insert(&image).unwrap();
        assert!(matches!(
            outcome,
            InsertOutcome::MovedTop | InsertOutcome::Suppressed
        ));
        assert!(path.exists());
        assert_eq!(first.list(10).unwrap().len(), 1);
    }

    #[test]
    fn top_ordering_survives_future_timestamps() {
        let (_temp, mut store) = open_store();
        let old = Content::text("old").unwrap();
        store.insert(&old).unwrap();
        let old_id = store.list(10).unwrap()[0].id;
        let future = now_ms().saturating_add(1_000_000_000);
        store
            .conn
            .execute(
                "UPDATE items SET created_at = ?1 WHERE id = ?2",
                params![future, old_id],
            )
            .unwrap();
        let new = Content::text("new").unwrap();
        assert_eq!(store.insert(&new).unwrap(), InsertOutcome::New);
        let items = store.list(10).unwrap();
        assert_eq!(items[0].text, "new");
        assert!(items[0].created_at_ms > future);
        assert_eq!(store.insert(&old).unwrap(), InsertOutcome::MovedTop);
        let items = store.list(10).unwrap();
        assert_eq!(items[0].text, "old");
        assert!(items[0].created_at_ms > items[1].created_at_ms);
    }

    #[test]
    fn invalid_row_data_reports_specific_error() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        store
            .conn
            .execute("UPDATE items SET width = -1", [])
            .unwrap();
        assert!(matches!(
            store.list(10),
            Err(StoreError::InvalidRowData(field)) if field == "width"
        ));
    }

    #[test]
    fn item_debug_is_redacted() {
        let (_temp, mut store) = open_store();
        store
            .insert(&Content::text("SECRET_ITEM_TEXT").unwrap())
            .unwrap();
        store
            .insert(&Content::image("image/png", png(4, 4)).unwrap())
            .unwrap();
        let items = store.list(10).unwrap();
        let text_item = items
            .iter()
            .find(|item| item.kind == ItemKind::Text)
            .unwrap();
        let rendered = format!("{text_item:?}");
        assert!(!rendered.contains("SECRET_ITEM_TEXT"));
        assert!(rendered.contains("text_chars: 16"));
        let image_item = items
            .iter()
            .find(|item| item.kind == ItemKind::Image)
            .unwrap();
        let rendered = format!("{image_item:?}");
        assert!(!rendered.contains("images/"));
        assert!(rendered.contains("has_image: true"));
    }
}
