//! Shared two-phase GitHub sync. Stage network results outside platform locks,
//! then commit against current local state. Mobile adapters expose the result
//! as JSON. Desktop merges the returned journal with any in-flight UI edits.
use crate::{
    cloud_sync::{valid_hash, CloudBook, DeviceSnapshot, SyncJournal},
    epub::EpubBook,
    github_sync::{
        complete_transfer, record_transfer_failure, sync_phase, SyncPhase, TransferFailure,
    },
    library::Library,
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Serialize, Deserialize)]
pub struct StagedBook {
    pub info: CloudBook,
}
#[derive(Serialize, Deserialize)]
pub struct PreparedResult {
    #[serde(default)]
    pub owner: String,
    pub own: DeviceSnapshot,
    pub snapshots: Vec<DeviceSnapshot>,
    pub downloaded: Vec<StagedBook>,
    pub uploaded: usize,
    pub skipped: usize,
    #[serde(default)]
    pub confirmed_archives: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub failed: Vec<TransferFailure>,
    #[serde(default)]
    pub next_retry_after: Option<u64>,
    #[serde(default)]
    pub terminal_error: Option<String>,
    #[serde(default)]
    pub annotation_error: Option<String>,
}

pub(super) fn stage_path(data_dir: &str, hash: &str) -> Result<PathBuf, String> {
    if !valid_hash(hash) {
        return Err("Invalid staged book hash".into());
    }
    Ok(PathBuf::from(data_dir)
        .join("github-sync-staging")
        .join(format!("{hash}.epub")))
}
pub struct SyncRequest {
    pub token: String,
    pub owner: String,
    pub cancel: Arc<AtomicBool>,
    pub count_contributions: bool,
    pub phase: SyncPhase,
    pub retry_failed: bool,
}

pub fn prepare(
    data_dir: &str,
    library: Library,
    mut journal: SyncJournal,
    request: SyncRequest,
) -> Result<PreparedResult, String> {
    let SyncRequest {
        token,
        owner,
        cancel,
        count_contributions,
        phase,
        retry_failed,
    } = request;
    for entry in &library.books {
        if cancel.load(Ordering::SeqCst) {
            return Err("Sync cancelled".into());
        }
        journal.seed_entry(data_dir, entry);
    }
    let mut own = journal.own;
    let (books, skipped) = super::prepare_catalog(
        data_dir,
        library.books,
        &mut own,
        &journal.seen,
        &cancel,
        phase,
    )?;
    let mut result = sync_phase(
        token,
        owner.clone(),
        own,
        books,
        cancel.clone(),
        count_contributions,
        phase,
        data_dir,
        retry_failed,
    )?;
    let mut downloaded = Vec::new();
    for book in result.downloaded {
        if cancel.load(Ordering::SeqCst) {
            return Err("Sync cancelled".into());
        }
        let path = stage_path(data_dir, &book.info.hash)?;
        let staged = (|| {
            std::fs::create_dir_all(path.parent().unwrap())
                .map_err(|_| "Cannot create sync staging directory")?;
            book.save_to(&path)?;
            EpubBook::open_cached(&path, &PathBuf::from(data_dir).join(".cache/chapter-index"))
                .map_err(|_| "Downloaded file is not a valid EPUB")?;
            Ok::<_, String>(())
        })();
        if let Err(error) = staged {
            let _ = std::fs::remove_file(&path);
            result.failed = record_transfer_failure(
                data_dir,
                &owner,
                &result.own.device_id,
                "download",
                &book.info,
                error,
            )?;
            result.next_retry_after = Some(30);
            continue;
        }
        downloaded.push(StagedBook { info: book.info });
    }
    Ok(PreparedResult {
        owner,
        own: result.own,
        snapshots: result.snapshots,
        downloaded,
        uploaded: result.uploaded,
        skipped,
        confirmed_archives: result.confirmed_archives,
        failed: result.failed,
        next_retry_after: result.next_retry_after,
        terminal_error: result.terminal_error,
        annotation_error: result.annotation_error,
    })
}

pub struct CommittedSync {
    pub journal: SyncJournal,
    pub moved: Vec<crate::sharing::CommittedProgress>,
    pub imported: usize,
    pub result: PreparedResult,
}

/// Only the journal owner may publish the result. In particular a desktop
/// worker must never write the journal concurrently with the reading window.
pub fn commit(
    data_dir: &str,
    mut journal: SyncJournal,
    mut prepared: PreparedResult,
) -> Result<CommittedSync, String> {
    journal.own.merge_own(&prepared.own)?;
    crate::reading_activity::import(data_dir, &journal.own.device_id, &prepared.snapshots)?;
    journal.seen.extend(prepared.own.progress.keys().cloned());
    let latest = crate::cloud_progress::latest_records(&prepared.snapshots, &journal.own);
    let mut library = Library::load_from(data_dir)?;
    crate::library::archive::ArchiveStore::apply_verified(
        data_dir,
        &mut library,
        &prepared.snapshots,
        &journal.own,
        &prepared.confirmed_archives,
    )?;
    let mut paths = super::paths_by_hash(data_dir, &library);
    let mut imported = 0;
    for book in std::mem::take(&mut prepared.downloaded) {
        let staged = stage_path(data_dir, &book.info.hash)?;
        let hidden = crate::library::archive::ArchiveStore::load(data_dir)?.hidden(&book.info.hash);
        if !hidden
            && !paths.get(&book.info.hash).is_some_and(|candidates| {
                candidates
                    .iter()
                    .any(|path| crate::file_hash(path).is_ok_and(|hash| hash == book.info.hash))
            })
        {
            match super::import_staged(data_dir, &mut library, &staged, &book.info) {
                Ok(entry) => {
                    paths.insert(book.info.hash.clone(), vec![entry.path]);
                    journal.seen.insert(book.info.hash.clone());
                    imported += 1;
                }
                Err(error) => {
                    prepared.failed = record_transfer_failure(
                        data_dir,
                        &prepared.owner,
                        &journal.own.device_id,
                        "download",
                        &book.info,
                        error,
                    )?;
                    prepared.next_retry_after = Some(30);
                    let _ = std::fs::remove_file(staged);
                    continue;
                }
            }
        }
        // Hidden, already present, or successfully imported. No retry is needed.
        prepared.failed = complete_transfer(
            data_dir,
            &prepared.owner,
            &journal.own.device_id,
            "download",
            &book.info.hash,
        )?;
        let _ = std::fs::remove_file(staged);
    }
    let mut moved = Vec::new();
    for (hash, record) in latest {
        let mut accepted = false;
        for path in paths.get(&hash).into_iter().flatten() {
            use crate::cloud_progress::IncomingPosition;
            if library.position_already_saved(data_dir, path, &record) {
                accepted = true;
                continue;
            }
            match library.apply_incoming(data_dir, path, &record)? {
                IncomingPosition::Invalid => {
                    prepared.skipped += 1;
                    continue;
                }
                IncomingPosition::Superseded => continue,
                IncomingPosition::Moved => moved.push(crate::sharing::CommittedProgress {
                    path: path.clone(),
                    record: record.clone(),
                }),
                IncomingPosition::Unchanged => {}
            }
            accepted = true;
        }
        if accepted {
            journal.accept(&record);
            journal.applied.insert(hash, record.progress.timestamp);
        }
    }
    if let Err(error) = crate::github_sync::apply_cached_annotations(data_dir, &prepared.owner) {
        prepared.annotation_error.get_or_insert(error);
    }
    journal.apply_recent(data_dir, &mut library, &prepared.snapshots)?;
    Ok(CommittedSync {
        journal,
        moved,
        imported,
        result: prepared,
    })
}

pub fn apply(
    data_dir: &str,
    journal: SyncJournal,
    prepared: PreparedResult,
    open_path: &str,
) -> Result<serde_json::Value, String> {
    let CommittedSync {
        journal,
        moved,
        imported,
        result: prepared,
    } = commit(data_dir, journal, prepared)?;
    journal.save(data_dir)?;
    let offer = moved
        .iter()
        .find(|notice| notice.path == open_path)
        .map(|notice| notice.record.progress.viewport_notice(open_path));
    let updated: Vec<_> = moved.iter().map(|notice| {
        serde_json::json!({"path":notice.path,"chapter":notice.record.progress.chapter})
    }).collect();
    Ok(serde_json::json!({
        "uploaded": prepared.uploaded,
        "downloaded": imported,
        "skipped": prepared.skipped,
        "offer": offer,
        "updated": updated,
        "failed": prepared.failed,
        "next_retry_after": prepared.next_retry_after,
        "terminal_error": prepared.terminal_error,
        "annotation_error": prepared.annotation_error,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_rejects_path_traversal() {
        assert!(stage_path("/tmp", "../../secret").is_err());
    }
    use crate::sharing::ProgressEntry;
    fn apply(
        root: &str,
        device: &str,
        prepared: PreparedResult,
        open: &str,
    ) -> Result<serde_json::Value, String> {
        super::apply(root, SyncJournal::load(root, device), prepared, open)
    }
    fn fixture() -> (tempfile::TempDir, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap().to_owned();
        let txt = dir.path().join("source.txt");
        std::fs::write(
            &txt,
            "第一章 开始\n中文阅读。\n第二章 回读\n继续阅读。\n第三章 结束\n最后一章。",
        )
        .unwrap();
        let result =
            crate::txt::convert_txt_to_epub(&txt, dir.path(), &Default::default()).unwrap();
        let mut library = Library::load_from(&data_dir).unwrap();
        let entry = library
            .add_or_update(
                &data_dir,
                "Book".into(),
                result.epub_path.to_string_lossy().into_owned(),
                1,
                None,
            )
            .unwrap();
        let hash = EpubBook::file_hash(&entry.path).unwrap();
        library.books[0].last_opened = 10;
        library.save_to(&data_dir).unwrap();
        (dir, entry.path, hash)
    }
    fn progress(hash: &str, chapter: usize, timestamp: u64) -> ProgressEntry {
        ProgressEntry {
            book_hash: hash.into(),
            title: "Book".into(),
            chapter,
            block: 0,
            char_offset: 0,
            chapter_title: None,
            timestamp,
        }
    }
    fn prepared(hash: &str) -> PreparedResult {
        let mut own = DeviceSnapshot::new("mobile-test".into());
        own.progress.insert(hash.into(), progress(hash, 1, 20));
        let mut remote = DeviceSnapshot::new("desktop-test".into());
        remote.progress.insert(hash.into(), progress(hash, 0, 30));
        PreparedResult {
            owner: "tester".into(),
            own,
            snapshots: vec![remote],
            downloaded: vec![],
            uploaded: 0,
            skipped: 0,
            confirmed_archives: Default::default(),
            failed: vec![],
            next_retry_after: None,
            terminal_error: None,
            annotation_error: None,
        }
    }
    #[test]
    fn download_does_not_seed_an_unvalidated_remote_chapter() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let bytes = include_bytes!("../../tests/fixtures/native-typography.epub");
        let hash = crate::bytes_hash(bytes);
        let path = stage_path(root, &hash).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let mut result = prepared(&hash);
        result.snapshots[0].progress.get_mut(&hash).unwrap().chapter = 9999;
        result.downloaded.push(StagedBook {
            info: CloudBook {
                hash,
                title: "Downloaded".into(),
                size: bytes.len() as u64,
            },
        });
        let applied = apply(root, "mobile-test", result, "").unwrap();
        assert_eq!(applied["downloaded"], 1);
        assert_eq!(applied["skipped"], 1);
        assert_eq!(Library::load_from(root).unwrap().books[0].last_chapter, 0);
    }

    #[test]
    fn syncing_an_untouched_shelf_does_not_create_reading_edits_or_rewrite_configs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let entry = library
            .add_or_update_from_bytes(
                root,
                "Book".into(),
                include_bytes!("../../tests/fixtures/native-typography.epub"),
                0,
                None,
            )
            .unwrap();
        let config_path = dir.path().join("books").join(format!("{}.json", entry.id));
        let before = std::fs::read(&config_path).unwrap();
        let hash = crate::file_hash(&entry.path).unwrap();
        let mut result = prepared(&hash);
        result.snapshots.clear();
        result.own = SyncJournal::load(root, "mobile-test").own;
        let applied = apply(root, "mobile-test", result, &entry.path).unwrap();
        assert_eq!(applied["updated"], serde_json::json!([]));
        assert_eq!(std::fs::read(config_path).unwrap(), before);
        assert!(Library::load_book_config(root, &entry.id)
            .unwrap()
            .unwrap()
            .reading_version()
            .is_none());
    }

    #[test]
    fn newer_local_progress_wins_over_inflight_result() {
        let (dir, _, hash) = fixture();
        let data_dir = dir.path().to_str().unwrap();
        let mut journal = SyncJournal::load(data_dir, "mobile-test");
        journal.record(progress(&hash, 2, 40));
        journal.save(data_dir).unwrap();
        Library::load_from(data_dir)
            .unwrap()
            .update_position(
                data_dir,
                &Library::load_from(data_dir).unwrap().books[0].path,
                2,
                None,
                0,
                0,
            )
            .unwrap();
        let result = apply(data_dir, "mobile-test", prepared(&hash), "").unwrap();
        assert!(result["offer"].is_null());
        assert_eq!(
            SyncJournal::load(data_dir, "mobile-test").own.progress[&hash].chapter,
            2
        );
        assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    }
    #[test]
    fn remote_reread_can_restore_an_earlier_chapter_for_closed_book() {
        let (dir, _, hash) = fixture();
        let data_dir = dir.path().to_str().unwrap();
        apply(data_dir, "mobile-test", prepared(&hash), "").unwrap();
        assert_eq!(
            Library::load_from(data_dir).unwrap().books[0].last_chapter,
            0
        );
        assert_eq!(
            SyncJournal::load(data_dir, "mobile-test").applied[&hash],
            30
        );
    }
    #[test]
    fn invalid_remote_coordinate_does_not_corrupt_persisted_position() {
        let (dir, _, hash) = fixture();
        let mut invalid = prepared(&hash);
        invalid.snapshots[0]
            .progress
            .get_mut(&hash)
            .unwrap()
            .chapter = usize::MAX;
        assert!(apply(dir.path().to_str().unwrap(), "mobile-test", invalid, "").is_err());
        let mut result = prepared(&hash);
        result.snapshots[0].progress.get_mut(&hash).unwrap().chapter = 99999;
        let applied = apply(dir.path().to_str().unwrap(), "mobile-test", result, "").unwrap();
        assert_eq!(applied["skipped"], 1);
        assert_eq!(
            Library::load_from(dir.path().to_str().unwrap())
                .unwrap()
                .books[0]
                .last_chapter,
            1
        );
    }
    #[test]
    fn recent_only_update_keeps_source_time_and_never_becomes_a_local_open() {
        let (dir, _, hash) = fixture();
        let root = dir.path().to_str().unwrap();
        let mut incoming = prepared(&hash);
        incoming.snapshots[0]
            .progress
            .get_mut(&hash)
            .unwrap()
            .chapter = 1;
        let event = crate::cloud_recent::ReadingEvent {
            opened_ms: 1_800_000_000_321,
            device: "desktop-test".into(),
        };
        incoming.snapshots[0]
            .recent_reading
            .insert(hash.clone(), event.clone());
        apply(root, "mobile-test", incoming, "").unwrap();
        assert_eq!(
            Library::load_from(root).unwrap().books[0].last_opened,
            event.opened_ms
        );
        let journal = SyncJournal::load(root, "mobile-test");
        assert_eq!(journal.own.recent_reading[&hash], event);
        apply(root, "mobile-test", prepared(&hash), "").unwrap();
        assert_eq!(
            SyncJournal::load(root, "mobile-test").own.recent_reading[&hash],
            event
        );
    }
    #[test]
    fn failed_book_import_does_not_undo_already_applied_progress() {
        let (dir, _, hash) = fixture();
        let root = dir.path().to_str().unwrap();
        apply(root, "mobile-test", prepared(&hash), "").unwrap();
        let mut files = prepared(&hash);
        files.downloaded.push(StagedBook {
            info: CloudBook {
                hash: "b".repeat(64),
                title: "Missing staged file".into(),
                size: 10,
            },
        });
        let result = apply(root, "mobile-test", files, "").unwrap();
        assert_eq!(result["failed"].as_array().unwrap().len(), 1);
        assert_eq!(result["downloaded"], 0);
        assert_eq!(Library::load_from(root).unwrap().books[0].last_chapter, 0);
        assert_eq!(SyncJournal::load(root, "mobile-test").applied[&hash], 30);
    }
}
