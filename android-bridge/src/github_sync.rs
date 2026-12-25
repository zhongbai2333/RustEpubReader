//! Network staging is independent of serialized catalog commits on the Android IO worker.
use jni::{
    objects::{JClass, JString},
    sys::jstring,
    JNIEnv,
};
use reader_core::{
    cloud_sync::SyncJournal,
    github_sync::{
        mobile::{self, PreparedResult, SyncRequest},
        SyncPhase,
    },
    library::Library,
    library::ReaderLocation,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

static JOURNAL_LOCK: Mutex<()> = Mutex::new(());
static EPOCH: AtomicU64 = AtomicU64::new(0);
static ACTIVE: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

fn journal(data_dir: &str) -> SyncJournal {
    let device_id = super::get_peer_store(data_dir)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .device_id
        .clone();
    SyncJournal::load(data_dir, &device_id)
}
pub(super) fn seed_local(data_dir: &str, path: &str) {
    let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut journal = journal(data_dir);
    if let Ok(library) = Library::read_snapshot(data_dir) {
        if let Some(entry) = library.books.iter().find(|e| e.path == path) {
            journal.seed_entry(data_dir, entry);
        }
    }
    let _ = journal.save(data_dir);
}
pub(super) fn commit_local(
    data_dir: &str,
    path: &str,
    location: ReaderLocation,
    title: Option<String>,
    event_ms: u64,
) -> Result<bool, String> {
    let store = super::get_peer_store(data_dir);
    let device = store
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .device_id
        .clone();
    let record = {
        let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reader_core::cloud_progress::commit_local(
            data_dir,
            &device,
            path,
            location,
            title,
            Some(event_ms),
        )?
    };
    if let Some(record) = record {
        let mut live = store.lock().unwrap_or_else(|e| e.into_inner());
        live.merge_record(record);
        live.save(data_dir);
        return Ok(true);
    }
    Ok(false)
}
pub(super) fn accept_committed(
    data_dir: &str,
    device: &str,
    notices: &[reader_core::sharing::CommittedProgress],
) -> Result<(), String> {
    if notices.is_empty() {
        return Ok(());
    }
    let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut journal = SyncJournal::load(data_dir, device);
    for notice in notices {
        journal.accept(&notice.record);
    }
    journal.save(data_dir)
}
fn run(
    data_dir: &str,
    token: String,
    owner: String,
    cancel: Arc<AtomicBool>,
    count_contributions: bool,
    phase: SyncPhase,
    retry_failed: bool,
) -> Result<PreparedResult, String> {
    let (library, journal) = {
        let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        (Library::read_snapshot(data_dir)?, journal(data_dir))
    };
    mobile::prepare(
        data_dir,
        library,
        journal,
        SyncRequest {
            token,
            owner,
            cancel,
            count_contributions,
            phase,
            retry_failed,
        },
    )
}
fn apply(
    data_dir: &str,
    prepared: PreparedResult,
    open_path: &str,
    epoch: u64,
) -> Result<serde_json::Value, String> {
    let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Cancellation can race decoding or waiting for the journal. Once admitted,
    // finish the disk transaction even if the view stops accepting UI results.
    if EPOCH.load(Ordering::SeqCst) != epoch {
        return Err("Sync cancelled".into());
    }
    mobile::apply(data_dir, journal(data_dir), prepared, open_path)
}
fn output(env: &mut JNIEnv, result: Result<serde_json::Value, String>) -> jstring {
    let value = match result {
        Ok(value) => serde_json::json!({"ok":true,"result":value}),
        Err(error) => serde_json::json!({"ok":false,"error":error}),
    };
    env.new_string(value.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
#[unsafe(no_mangle)]
pub extern "C" fn Java_com_zhongbai233_epub_reader_RustBridge_runGithubSync(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    token: JString,
    owner: JString,
    epoch: jni::sys::jlong,
    count_contributions: jni::sys::jboolean,
    progress_only: jni::sys::jboolean,
    retry_failed: jni::sys::jboolean,
) -> jstring {
    let result = (|| {
        let data_dir: String = env
            .get_string(&data_dir)
            .map_err(|_| "Invalid data directory")?
            .into();
        let token: String = env.get_string(&token).map_err(|_| "Invalid token")?.into();
        let owner: String = env
            .get_string(&owner)
            .map_err(|_| "Invalid account")?
            .into();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            if epoch as u64 != EPOCH.load(Ordering::SeqCst) {
                return Err("Sync cancelled".into());
            }
            if active.is_some() {
                return Err("A sync request is already running".into());
            }
            *active = Some(cancel.clone());
        }
        let result = run(
            &data_dir,
            token,
            owner,
            cancel,
            count_contributions != 0,
            if progress_only != 0 {
                SyncPhase::Progress
            } else {
                SyncPhase::Books
            },
            retry_failed != 0,
        );
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let prepared = result?;
        serde_json::to_value(prepared).map_err(|_| "Cannot encode sync result".into())
    })();
    output(&mut env, result)
}
#[unsafe(no_mangle)]
pub extern "C" fn Java_com_zhongbai233_epub_reader_RustBridge_applyGithubSync(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    payload: JString,
    open_path: JString,
    epoch: jni::sys::jlong,
) -> jstring {
    let result = (|| {
        let data_dir: String = env
            .get_string(&data_dir)
            .map_err(|_| "Invalid data directory")?
            .into();
        let payload: String = env
            .get_string(&payload)
            .map_err(|_| "Invalid sync result")?
            .into();
        let open_path: String = env
            .get_string(&open_path)
            .map_err(|_| "Invalid open book path")?
            .into();
        if payload.len() > 4 * 1024 * 1024 {
            return Err("Sync result exceeds size limit".into());
        }
        let prepared: PreparedResult =
            serde_json::from_str(&payload).map_err(|_| "Invalid sync result")?;
        prepared.own.validate()?;
        for snapshot in &prepared.snapshots {
            snapshot.validate()?
        }
        apply(&data_dir, prepared, &open_path, epoch as u64)
    })();
    output(&mut env, result)
}
#[unsafe(no_mangle)]
pub extern "C" fn Java_com_zhongbai233_epub_reader_RustBridge_cancelGithubSync(
    _env: JNIEnv,
    _class: JClass,
) {
    let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    EPOCH.fetch_add(1, Ordering::SeqCst);
    if let Some(cancel) = active.as_ref() {
        cancel.store(true, Ordering::SeqCst);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn Java_com_zhongbai233_epub_reader_RustBridge_githubSyncEpoch(
    _env: JNIEnv,
    _class: JClass,
) -> jni::sys::jlong {
    EPOCH.load(Ordering::SeqCst) as jni::sys::jlong
}

pub(super) fn opened(data_dir: &str, path: &str) -> Result<(), String> {
    let _guard = JOURNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut library = Library::load_from(data_dir)?;
    library.set_last_opened(data_dir, path, reader_core::now_millis())?;
    let journal = journal(data_dir);
    journal.save(data_dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reader_core::{cloud_sync::DeviceSnapshot, epub::EpubBook, sharing::ProgressEntry};
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    fn fixture() -> (tempfile::TempDir, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap().to_owned();
        let peer = reader_core::sharing::PeerStore {
            device_id: "android-test".into(),
            ..Default::default()
        };
        *super::super::GLOBAL_PEER_STORE.lock().unwrap() =
            Some((data_dir.clone(), Arc::new(Mutex::new(peer))));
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
        let mut own = DeviceSnapshot::new("android-test".into());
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
    fn latest_progress_updates_open_android_catalog_and_emits_ui_locator() {
        let _test = TEST_LOCK.lock().unwrap();
        let (dir, path, hash) = fixture();
        let data_dir = dir.path().to_str().unwrap();
        let epoch = EPOCH.load(Ordering::SeqCst);
        let stale = apply(data_dir, prepared(&hash), &path, epoch.wrapping_sub(1));
        assert_eq!(stale.unwrap_err(), "Sync cancelled");
        assert_eq!(
            Library::read_snapshot(data_dir).unwrap().books[0].last_chapter,
            1
        );
        let mut staged = prepared(&hash);
        // An actual edit outranks any legacy seconds-only record. Compare two
        // modern edits here to exercise ordering by capture time.
        staged.snapshots[0].progress_versions.insert(
            hash.clone(),
            reader_core::cloud_progress::ProgressVersion {
                modified_ms: 30_000,
                device: "desktop-test".into(),
                legacy: false,
            },
        );
        let result = apply(data_dir, staged, &path, epoch).unwrap();
        assert_eq!(result["offer"]["chapter"], 0);
        // Queuing before a newer remote commit cannot turn into a fresh edit.
        assert!(!commit_local(
            data_dir,
            &path,
            ReaderLocation {
                chapter: 2,
                ..Default::default()
            },
            None,
            1000
        )
        .unwrap());
        assert_eq!(
            Library::load_from(data_dir).unwrap().books[0].last_chapter,
            0
        );
        assert!(SyncJournal::load(data_dir, "android-test")
            .own
            .validate()
            .is_ok());
    }
    #[test]
    fn newer_android_local_progress_wins_over_inflight_desktop_result() {
        let _test = TEST_LOCK.lock().unwrap();
        let (dir, path, hash) = fixture();
        let data_dir = dir.path().to_str().unwrap();
        commit_local(
            data_dir,
            &path,
            ReaderLocation {
                chapter: 2,
                ..Default::default()
            },
            None,
            reader_core::now_millis(),
        )
        .unwrap();
        let store = super::super::get_peer_store(data_dir);
        let peer = store.lock().unwrap();
        assert_eq!(peer.progress_version(&hash).device, "android-test");
        drop(peer);
        let result = apply(data_dir, prepared(&hash), "", EPOCH.load(Ordering::SeqCst)).unwrap();
        assert!(result["offer"].is_null());
        assert_eq!(
            SyncJournal::load(data_dir, "android-test").own.progress[&hash].chapter,
            2
        );
        assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    }
}
