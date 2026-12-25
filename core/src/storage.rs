//! Durable JSON snapshots. Invalid originals are never silently replaced by defaults.
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    name.into()
}

/// Write beside the destination, sync its bytes, then atomically replace it.
/// Unique temporary names avoid collisions between independent writers.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish(path, |file| file.write_all(bytes))
}

/// Stream large imports into a sibling file; a failed copy cannot truncate an
/// existing destination or allocate a full publication in memory.
pub fn copy_file(source: &Path, destination: &Path) -> Result<(), String> {
    let mut source =
        fs::File::open(source).map_err(|e| format!("Cannot read {}: {e}", source.display()))?;
    publish(destination, |file| {
        std::io::copy(&mut source, file).map(|_| ())
    })
}

fn publish(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid storage path")?;
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create storage: {e}"))?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        #[cfg(unix)]
        {
            // A completed rename must survive a power loss as well as a process crash.
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|e| format!("Cannot save {}: {e}", path.display()))
}

/// Missing primary files represent new/deleted state. Only recover invalid JSON,
/// never a deliberate deletion or an I/O error. Keep the exact validated bytes
/// so a subsequent save cannot back up a different, unvalidated file.
fn load_snapshot<T: DeserializeOwned>(path: &Path) -> Result<Option<(T, Vec<u8>)>, String> {
    let original = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    if let Ok(value) = serde_json::from_slice(&original) {
        return Ok(Some((value, original)));
    }
    let backup = backup_path(path);
    let bytes = fs::read(&backup).map_err(|e| {
        format!(
            "Invalid stored data: {}. Cannot read backup: {e}",
            path.display()
        )
    })?;
    let value = serde_json::from_slice(&bytes)
        .map_err(|_| format!("Invalid stored data: {}", backup.display()))?;
    let evidence = path.with_extension(format!("json.corrupt.{}", uuid::Uuid::new_v4()));
    replace(&evidence, &original)?;
    replace(path, &bytes)?;
    Ok(Some((value, bytes)))
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    Ok(load_snapshot(path)?.map(|(value, _)| value))
}

/// Retain the previous schema-valid snapshot before publishing a new one.
/// Reading/recovery must succeed first, so invalid files cannot become empty data.
pub fn save<T: Serialize + DeserializeOwned>(path: &Path, value: &T) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|e| format!("Cannot encode stored data: {e}"))?;
    let _: T = serde_json::from_slice(&bytes).map_err(|_| "Invalid stored data")?;
    // The first save is its own recovery copy.
    let previous = load_snapshot::<T>(path)?.map(|(_, old)| old);
    replace(&backup_path(path), previous.as_deref().unwrap_or(&bytes))?;
    replace(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn interrupted_streaming_copy_preserves_destination_and_removes_its_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fs::write(&path, b"original").unwrap();
        let result = publish(&path, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn backup_failure_cannot_truncate_a_healthy_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.json");
        fs::write(&path, b"{\"note\":\"kept\"}").unwrap();
        fs::create_dir(backup_path(&path)).unwrap();
        assert!(save(&path, &json!({"note":"lost"})).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{\"note\":\"kept\"}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn parseable_json_with_invalid_schema_is_not_a_valid_backup() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Document {
            notes: Vec<String>,
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.json");
        fs::write(&path, b"{}").unwrap();
        fs::write(backup_path(&path), b"{}").unwrap();
        assert!(load::<Document>(&path).is_err());
        assert!(save(&path, &Document { notes: vec![] }).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    }
    #[test]
    fn previous_valid_snapshot_recovers_without_destroying_corrupt_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.json");
        save(&path, &json!({"note":"original"})).unwrap();
        save(&path, &json!({"note":"new"})).unwrap();
        fs::write(&path, b"interrupted").unwrap();
        assert_eq!(
            load::<Value>(&path).unwrap(),
            Some(json!({"note":"original"}))
        );
        assert!(fs::read_dir(dir.path())
            .unwrap()
            .any(|e| fs::read(e.unwrap().path()).unwrap() == b"interrupted"));
        assert_eq!(
            load::<Value>(&path).unwrap(),
            Some(json!({"note":"original"}))
        );
    }
    #[test]
    fn unrecoverable_data_blocks_writes_and_retains_both_originals() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.json");
        fs::write(&path, b"bad primary").unwrap();
        fs::write(backup_path(&path), b"bad backup").unwrap();
        assert!(save(&path, &json!({})).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"bad primary");
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"bad backup");
    }
    #[test]
    fn deleted_primary_does_not_reappear_and_failed_replace_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.json");
        fs::write(backup_path(&path), b"{}").unwrap();
        assert!(load::<Value>(&path).unwrap().is_none());
        fs::create_dir(&path).unwrap();
        assert!(save(&path, &json!({})).is_err());
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
