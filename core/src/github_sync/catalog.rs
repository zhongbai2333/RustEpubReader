//! Local catalog preparation shared by desktop, Android and iOS.
use super::{LocalBook, SyncPhase};
use crate::{
    cloud_sync::{CloudBook, DeviceSnapshot, MAX_DOCUMENT_BYTES},
    epub::EpubBook,
    library::{BookEntry, Library},
    sharing::ProgressEntry,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
};

/// Progress sync must remain usable when the local EPUB is offline. Only the
/// books phase checks the file size or computes a missing content hash.
pub fn prepare_catalog(
    root: &str,
    entries: Vec<BookEntry>,
    own: &mut DeviceSnapshot,
    seen: &BTreeSet<String>,
    cancel: &AtomicBool,
    phase: SyncPhase,
) -> Result<(Vec<LocalBook>, usize), String> {
    let mut books = Vec::new();
    let mut skipped = 0;
    for entry in entries {
        if cancel.load(Ordering::SeqCst) {
            return Err("Sync cancelled".into());
        }
        let size = match phase {
            SyncPhase::Progress => None,
            SyncPhase::Books => match std::fs::metadata(&entry.path) {
                Ok(file) if file.len() <= MAX_DOCUMENT_BYTES => Some(file.len()),
                _ => {
                    skipped += 1;
                    continue;
                }
            },
        };
        let hash = Library::read_book_config(root, &entry.id)
            .and_then(|config| config.file_hash)
            .or_else(|| size.and_then(|_| EpubBook::file_hash(&entry.path).ok()));
        let Some(hash) = hash else {
            if size.is_some() {
                skipped += 1;
            }
            continue;
        };
        if !seen.contains(&hash) {
            own.progress
                .entry(hash.clone())
                .or_insert_with(|| ProgressEntry::from_library_entry(&entry, hash.clone()));
        }
        if let Some(size) = size {
            books.push(LocalBook {
                info: CloudBook {
                    hash,
                    title: entry.title,
                    size,
                },
                path: entry.path.into(),
            });
        }
    }
    Ok((books, skipped))
}

/// Index the post-reconciliation shelf once for downloads and reading progress.
/// Multiple local paths can refer to the same publication in legacy catalogs.
pub fn paths_by_hash(root: &str, library: &Library) -> BTreeMap<String, Vec<String>> {
    let mut paths = BTreeMap::<String, Vec<String>>::new();
    for entry in &library.books {
        if let Some(hash) = Library::read_book_config(root, &entry.id)
            .and_then(|c| c.file_hash)
            .or_else(|| EpubBook::file_hash(&entry.path).ok())
        {
            paths.entry(hash).or_default().push(entry.path.clone());
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_uses_cached_identity_even_when_the_epub_is_offline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let path = dir.path().join("sample.epub");
        std::fs::write(&path, b"sample").unwrap();
        let mut library = Library::load_from(root).unwrap();
        let entry = library
            .add_or_update(root, "test".into(), path.to_str().unwrap().into(), 0, None)
            .unwrap();
        let hash = EpubBook::file_hash(&entry.path).unwrap();
        std::fs::remove_file(&entry.path).unwrap();
        let mut own = DeviceSnapshot::new("local".into());
        let seen = BTreeSet::new();
        let cancel = AtomicBool::new(false);
        let (books, skipped) = prepare_catalog(
            root,
            vec![entry.clone()],
            &mut own,
            &seen,
            &cancel,
            SyncPhase::Progress,
        )
        .unwrap();
        assert!(books.is_empty());
        assert_eq!(skipped, 0);
        assert_eq!(own.progress[&hash].timestamp, 0);
        let (books, skipped) = prepare_catalog(
            root,
            vec![entry.clone()],
            &mut own,
            &seen,
            &cancel,
            SyncPhase::Books,
        )
        .unwrap();
        assert!(books.is_empty());
        assert_eq!(skipped, 1);
        cancel.store(true, Ordering::SeqCst);
        assert!(prepare_catalog(
            root,
            vec![entry],
            &mut own,
            &seen,
            &cancel,
            SyncPhase::Progress
        )
        .is_err());
    }
}
