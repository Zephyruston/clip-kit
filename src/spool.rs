//! Private runtime spool files for extension <-> app payload handoff.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;

use crate::content::MAX_IMAGE_BYTES;

pub const MAX_SPOOL_BYTES: u64 = MAX_IMAGE_BYTES as u64;
pub const STALE_SPOOL_AGE: Duration = Duration::from_secs(3_600);

static SPOOL_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum SpoolError {
    #[error("XDG_RUNTIME_DIR is unavailable")]
    NoRuntimeDir,
    #[error("runtime directory is unavailable or unsafe")]
    UnsafeRuntimeDir,
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid spool path")]
    InvalidPath,
    #[error("spool file is missing")]
    Missing,
    #[error("invalid spool size: 0 bytes")]
    InvalidSize,
    #[error("spool file is too large: {0} bytes")]
    TooLarge(u64),
    #[error("spool size mismatch: expected {expected}, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
}

/// A private per-user spool directory under `$XDG_RUNTIME_DIR/clip-kit/spool`.
#[derive(Debug, Clone)]
pub struct Spool {
    dir: PathBuf,
}

impl Spool {
    pub fn open_default() -> Result<Self, SpoolError> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or(SpoolError::NoRuntimeDir)?;
        Self::open_at(PathBuf::from(runtime).join("clip-kit").join("spool"))
    }

    pub fn open_at(dir: impl AsRef<Path>) -> Result<Self, SpoolError> {
        let dir = dir.as_ref().to_path_buf();
        let Some(parent) = dir.parent() else {
            return Err(SpoolError::InvalidPath);
        };
        let Some(runtime) = parent.parent() else {
            return Err(SpoolError::InvalidPath);
        };
        if dir.file_name().and_then(|name| name.to_str()) != Some("spool")
            || parent.file_name().and_then(|name| name.to_str()) != Some("clip-kit")
        {
            return Err(SpoolError::InvalidPath);
        }
        validate_runtime_dir(runtime)?;
        ensure_private_dir(parent)?;
        ensure_private_dir(&dir)?;
        let spool = Self { dir };
        spool.cleanup_stale(STALE_SPOOL_AGE);
        Ok(spool)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Write a new private spool file and return its absolute path.
    pub fn write(&self, bytes: &[u8]) -> Result<PathBuf, SpoolError> {
        let size = bytes.len() as u64;
        if size > MAX_SPOOL_BYTES {
            return Err(SpoolError::TooLarge(size));
        }
        let counter = SPOOL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("s-{}-{counter}-{}.bin", std::process::id(), random_hex());
        let path = self.dir.join(name);
        let result = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&path);
        }
        result?;
        Ok(path)
    }

    /// Validate that `path` is a direct regular-file entry in this spool directory.
    pub fn validate_path(&self, path: &Path) -> Result<PathBuf, SpoolError> {
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            return Err(SpoolError::InvalidPath);
        };
        if !is_valid_spool_name(name) {
            return Err(SpoolError::InvalidPath);
        }
        if path.parent() != Some(self.dir.as_path()) {
            return Err(SpoolError::InvalidPath);
        }
        Ok(path.to_path_buf())
    }

    /// Fast metadata validation used before handing a spool path to the worker.
    pub fn validate_pending(&self, path: &Path, expected_size: u64) -> Result<PathBuf, SpoolError> {
        let path = self.validate_path(path)?;
        if expected_size == 0 {
            self.remove(&path);
            return Err(SpoolError::InvalidSize);
        }
        if expected_size > MAX_SPOOL_BYTES {
            self.remove(&path);
            return Err(SpoolError::TooLarge(expected_size));
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(SpoolError::Missing);
            }
            Err(error) => return Err(SpoolError::Io(error)),
        };
        if !metadata.file_type().is_file() || metadata.uid() != current_uid() {
            self.remove(&path);
            return Err(SpoolError::InvalidPath);
        }
        if metadata.len() != expected_size {
            let actual = metadata.len();
            self.remove(&path);
            return Err(SpoolError::SizeMismatch {
                expected: expected_size,
                actual,
            });
        }
        Ok(path)
    }

    /// Validate and read a spool file, then remove it. Invalid/mismatched files are rejected.
    pub fn read_and_remove(&self, path: &Path, expected_size: u64) -> Result<Vec<u8>, SpoolError> {
        let path = self.validate_path(path)?;
        if expected_size == 0 {
            self.remove(&path);
            return Err(SpoolError::InvalidSize);
        }
        if expected_size > MAX_SPOOL_BYTES {
            self.remove(&path);
            return Err(SpoolError::TooLarge(expected_size));
        }
        let result = (|| -> Result<Vec<u8>, SpoolError> {
            let file = match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(SpoolError::Missing);
                }
                Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                    return Err(SpoolError::InvalidPath);
                }
                Err(error) => return Err(SpoolError::Io(error)),
            };
            let metadata = file.metadata()?;
            if !metadata.file_type().is_file() || metadata.uid() != current_uid() {
                return Err(SpoolError::InvalidPath);
            }
            let actual = metadata.len();
            if actual != expected_size {
                return Err(SpoolError::SizeMismatch {
                    expected: expected_size,
                    actual,
                });
            }
            let mut bytes = Vec::with_capacity(expected_size as usize);
            file.take(expected_size.saturating_add(1))
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 != expected_size {
                return Err(SpoolError::SizeMismatch {
                    expected: expected_size,
                    actual: bytes.len() as u64,
                });
            }
            Ok(bytes)
        })();
        self.remove(&path);
        result
    }

    /// Best-effort removal of a validated spool path.
    pub fn remove(&self, path: &Path) {
        if self.validate_path(path).is_ok() {
            let _ = fs::remove_file(path);
        }
    }

    /// Remove stale spool files older than `age`.
    pub fn cleanup_stale(&self, age: Duration) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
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
            let owned_name = (name.starts_with("s-") && name.ends_with(".bin"))
                || name.starts_with(".goutputstream-");
            if !owned_name {
                continue;
            }
            let stale = entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|file_age| file_age > age);
            if stale {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn validate_runtime_dir(path: &Path) -> Result<(), SpoolError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(SpoolError::UnsafeRuntimeDir);
        }
        Err(error) => return Err(SpoolError::Io(error)),
    };
    if !metadata.file_type().is_dir()
        || metadata.file_type().is_symlink()
        || metadata.uid() != current_uid()
    {
        return Err(SpoolError::UnsafeRuntimeDir);
    }
    Ok(())
}

fn ensure_private_dir(path: &Path) -> Result<(), SpoolError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
                return Err(SpoolError::InvalidPath);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().mode(0o700).create(path)?;
        }
        Err(error) => return Err(SpoolError::Io(error)),
    }
    ensure_dir_metadata(path)?;
    Ok(())
}

fn ensure_dir_metadata(path: &Path) -> Result<(), SpoolError> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_dir()
        || metadata.file_type().is_symlink()
        || metadata.uid() != current_uid()
    {
        return Err(SpoolError::InvalidPath);
    }
    if metadata.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    let metadata = fs::symlink_metadata(path)?;
    if metadata.uid() != current_uid()
        || metadata.permissions().mode() & 0o777 != 0o700
        || !metadata.file_type().is_dir()
    {
        return Err(SpoolError::InvalidPath);
    }
    Ok(())
}

fn current_uid() -> u32 {
    // Avoid unsafe libc calls: derive the effective uid from /proc/self/status on Linux.
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                let rest = line.strip_prefix("Uid:")?;
                let mut values = rest.split_whitespace();
                let _real = values.next()?;
                let effective = values.next().unwrap_or(_real);
                effective.parse::<u32>().ok()
            })
        })
        .unwrap_or(u32::MAX)
}

fn is_valid_spool_name(name: &str) -> bool {
    if name.len() <= 5 || name.contains("..") || !name.starts_with("s-") || !name.ends_with(".bin")
    {
        return false;
    }
    name.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    if let Ok(mut file) = File::open("/dev/urandom") {
        let _ = file.read_exact(&mut bytes);
    } else {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        bytes = nanos.to_le_bytes();
    }
    let mut out = String::with_capacity(16);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_runtime(temp: &TempDir) -> PathBuf {
        let runtime = temp.path().join("runtime");
        DirBuilder::new().mode(0o700).create(&runtime).unwrap();
        runtime
    }

    fn open_spool() -> (TempDir, Spool) {
        let temp = tempfile::tempdir().expect("tempdir");
        let runtime = create_runtime(&temp);
        let dir = runtime.join("clip-kit").join("spool");
        let spool = Spool::open_at(dir).expect("open spool");
        (temp, spool)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn write_and_read_roundtrip_with_private_permissions() {
        let (_temp, spool) = open_spool();
        let dir = spool.dir();
        assert_eq!(mode(dir), 0o700);
        assert_eq!(mode(dir.parent().unwrap()), 0o700);
        let path = spool.write(b"hello \x00\xff bytes").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("s-")
        );
        let bytes = spool.read_and_remove(&path, 14).unwrap();
        assert_eq!(bytes, b"hello \x00\xff bytes");
        assert!(!path.exists());
        assert!(matches!(
            spool.read_and_remove(&path, 14),
            Err(SpoolError::Missing)
        ));
    }

    #[test]
    fn rejects_traversal_and_outside_paths_without_touching_targets() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = create_runtime(&temp);
        let spool = Spool::open_at(runtime.join("clip-kit").join("spool")).unwrap();
        let outside = runtime.join("s-outside.bin");
        fs::write(&outside, b"keep").unwrap();
        assert!(matches!(
            spool.validate_path(&outside),
            Err(SpoolError::InvalidPath)
        ));
        assert!(matches!(
            spool.read_and_remove(&outside, 4),
            Err(SpoolError::InvalidPath)
        ));
        assert!(outside.exists());
        let traversal = spool.dir().join("..").join("s-escape.bin");
        assert!(matches!(
            spool.read_and_remove(&traversal, 4),
            Err(SpoolError::InvalidPath)
        ));
    }

    #[test]
    fn rejects_symlink_size_mismatch_and_oversized_files() {
        let (_temp, spool) = open_spool();
        let target = spool.dir().join("target.bin");
        fs::write(&target, b"abcd").unwrap();
        let link = spool.dir().join("s-link.bin");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(matches!(
            spool.read_and_remove(&link, 4),
            Err(SpoolError::InvalidPath)
        ));
        assert!(target.exists());

        let path = spool.write(b"abcd").unwrap();
        assert!(matches!(
            spool.read_and_remove(&path, 5),
            Err(SpoolError::SizeMismatch {
                expected: 5,
                actual: 4
            })
        ));
        assert!(!path.exists());

        let path = spool.write(b"abcd").unwrap();
        assert!(matches!(
            spool.read_and_remove(&path, 0),
            Err(SpoolError::InvalidSize)
        ));
        assert!(!path.exists());

        let path = spool.write(b"abcd").unwrap();
        assert!(matches!(
            spool.read_and_remove(&path, MAX_SPOOL_BYTES + 1),
            Err(SpoolError::TooLarge(_))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn write_rejects_oversized_payload() {
        let (_temp, spool) = open_spool();
        let big = vec![0u8; (MAX_SPOOL_BYTES + 1) as usize];
        assert!(matches!(spool.write(&big), Err(SpoolError::TooLarge(_))));
        assert_eq!(fs::read_dir(spool.dir()).unwrap().count(), 0);
    }

    #[test]
    fn cleanup_removes_only_stale_spool_files() {
        let (_temp, spool) = open_spool();
        let stale = spool.write(b"old").unwrap();
        let fresh = spool.write(b"new").unwrap();
        let stale_gio_temp = spool.dir().join(".goutputstream-STALE");
        let fresh_gio_temp = spool.dir().join(".goutputstream-FRESH");
        fs::write(&stale_gio_temp, b"old").unwrap();
        fs::write(&fresh_gio_temp, b"new").unwrap();
        let unrelated = spool.dir().join("keep.bin");
        fs::write(&unrelated, b"keep").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(7_200);
        for path in [&stale, &stale_gio_temp] {
            let file = OpenOptions::new().write(true).open(path).unwrap();
            file.set_modified(old_time).unwrap();
            drop(file);
        }
        spool.cleanup_stale(STALE_SPOOL_AGE);
        assert!(!stale.exists());
        assert!(!stale_gio_temp.exists());
        assert!(fresh.exists());
        assert!(fresh_gio_temp.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn rejects_missing_symlinked_or_misplaced_runtime_dir() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing").join("clip-kit").join("spool");
        assert!(matches!(
            Spool::open_at(missing),
            Err(SpoolError::UnsafeRuntimeDir)
        ));

        let real = temp.path().join("real-runtime");
        DirBuilder::new().mode(0o700).create(&real).unwrap();
        let link = temp.path().join("link-runtime");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            Spool::open_at(link.join("clip-kit").join("spool")),
            Err(SpoolError::UnsafeRuntimeDir)
        ));

        let misplaced = temp.path().join("runtime").join("spool");
        assert!(matches!(
            Spool::open_at(misplaced),
            Err(SpoolError::InvalidPath)
        ));
    }

    #[test]
    fn concurrent_writes_use_unique_paths() {
        let (_temp, spool) = open_spool();
        let a = spool.write(b"a").unwrap();
        let b = spool.write(b"b").unwrap();
        assert_ne!(a, b);
        assert_eq!(spool.read_and_remove(&a, 1).unwrap(), b"a");
        assert_eq!(spool.read_and_remove(&b, 1).unwrap(), b"b");
    }
}
