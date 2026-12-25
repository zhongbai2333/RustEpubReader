//! iOS owns the session lifetime and coordinates catalog writes with DATA_LOCK.
pub(crate) use reader_core::github_sync::mobile::PreparedResult;
use reader_core::{
    cloud_sync::{valid_hash, SyncJournal},
    github_sync::mobile::{self, SyncRequest},
    library::Library,
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn discard_staging(data_dir: &str) {
    // Only our own hash-named temporary EPUBs; no library files or user imports.
    let Ok(entries) = std::fs::read_dir(PathBuf::from(data_dir).join("github-sync-staging")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|s| s == "epub")
            && entry
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(valid_hash)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
pub(crate) fn run(
    data_dir: &str,
    device_id: &str,
    request: SyncRequest,
) -> Result<PreparedResult, String> {
    discard_staging(data_dir);
    let (library, journal) = {
        let _guard = super::DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        (
            Library::load_from(data_dir)?,
            SyncJournal::load(data_dir, device_id),
        )
    };
    mobile::prepare(data_dir, library, journal, request)
}

pub(crate) fn apply(
    cancel: &AtomicBool,
    data_dir: &str,
    device_id: &str,
    prepared: PreparedResult,
    open_path: &str,
) -> Result<serde_json::Value, String> {
    let _guard = super::DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::SeqCst) {
        return Err("Sync cancelled".into());
    }
    let journal = SyncJournal::load(data_dir, device_id);
    mobile::apply(data_dir, journal, prepared, open_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reader_core::{cloud_sync::DeviceSnapshot, epub::EpubBook, sharing::ProgressEntry};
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
            reader_core::txt::convert_txt_to_epub(&txt, dir.path(), &Default::default()).unwrap();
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
        let mut own = DeviceSnapshot::new("ios-test".into());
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
    fn latest_progress_updates_open_ios_catalog_and_emits_ui_locator() {
        let (dir, path, hash) = fixture();
        let data_dir = dir.path().to_str().unwrap();
        let result = apply(
            &AtomicBool::new(false),
            data_dir,
            "ios-test",
            prepared(&hash),
            &path,
        )
        .unwrap();
        let offer = &result["offer"];
        assert_eq!(offer["path"], path);
        assert_eq!(offer["chapter"], 0);
        assert_eq!(offer["block"], 0);
        assert_eq!(offer["char_offset"], 0);
        assert_eq!(
            Library::load_from(data_dir).unwrap().books[0].last_chapter,
            0
        );
        assert!(SyncJournal::load(data_dir, "ios-test")
            .own
            .validate()
            .is_ok());
    }
    #[test]
    fn prepared_result_is_discarded_on_cancel_before_apply() {
        let _session = super::super::TEST_SESSION_LOCK.lock().unwrap();
        let (dir, _, hash) = fixture();
        let root = dir.path().to_str().unwrap();
        let epoch = super::super::reader_ios_epoch();
        super::super::SESSION.lock().unwrap().pending = Some(super::super::Pending {
            epoch,
            root: root.into(),
            device: "ios-test".into(),
            result: prepared(&hash),
        });
        super::super::reader_ios_cancel_sync();
        let result = super::super::dispatch(
            serde_json::json!({"root":root,"device":"ios-test","op":"apply_sync","epoch":epoch}),
        );
        assert_eq!(result.unwrap_err(), "Sync cancelled");
        assert_eq!(Library::load_from(root).unwrap().books[0].last_chapter, 1);
        assert!(super::super::SESSION.lock().unwrap().pending.is_none());
    }

    #[test]
    fn cancelling_while_apply_waits_for_storage_does_not_block_or_write() {
        use crate::{
            reader_ios_cancel_sync, reader_ios_epoch, Pending, DATA_LOCK, SESSION,
            TEST_SESSION_LOCK,
        };
        let _session = TEST_SESSION_LOCK.lock().unwrap();
        let (dir, _, hash) = fixture();
        let root = dir.path().to_str().unwrap();
        let epoch = reader_ios_epoch();
        SESSION.lock().unwrap().pending = Some(Pending {
            epoch,
            root: root.into(),
            device: "ios-test".into(),
            result: prepared(&hash),
        });
        let storage = DATA_LOCK.lock().unwrap();
        let request =
            serde_json::json!({"root":root,"device":"ios-test","op":"apply_sync","epoch":epoch});
        let worker = std::thread::spawn(move || crate::dispatch(request));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !SESSION.try_lock().is_ok_and(|s| s.active.is_some()) {
            if std::time::Instant::now() >= deadline {
                drop(storage);
                panic!("Apply did not release the session while waiting for storage");
            }
            std::thread::yield_now();
        }
        reader_ios_cancel_sync();
        drop(storage);
        assert_eq!(worker.join().unwrap().unwrap_err(), "Sync cancelled");
        assert!(SESSION.lock().unwrap().active.is_none());
        assert_eq!(
            Library::read_snapshot(root).unwrap().books[0].last_chapter,
            1
        );
    }
}
