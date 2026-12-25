//! Owned JSON C ABI for Swift. Only owned values and opaque operation IDs cross it.
mod annotations;
mod image_transport;
mod nearby;
mod sync;
mod txt_import;
use reader_core::{
    cloud_sync::{valid_device_id, SyncJournal},
    epub::EpubBook,
    library::ReaderLocation,
    library::{BookEntry, Library},
};
use serde_json::{json, Value};
use std::{
    ffi::{CStr, CString},
    os::raw::c_char,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

pub(crate) static DATA_LOCK: Mutex<()> = Mutex::new(());
struct Pending {
    epoch: u64,
    root: String,
    device: String,
    result: sync::PreparedResult,
}
#[derive(Default)]
struct Session {
    epoch: u64,
    active: Option<Arc<AtomicBool>>,
    pending: Option<Pending>,
}
struct ActiveReset {
    cancel: Arc<AtomicBool>,
    armed: bool,
}
impl Drop for ActiveReset {
    fn drop(&mut self) {
        if self.armed {
            let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            if session
                .active
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &self.cancel))
            {
                session.active = None;
            }
        }
    }
}
static SESSION: Mutex<Session> = Mutex::new(Session {
    epoch: 0,
    active: None,
    pending: None,
});

/// # Safety
/// `text` must point to a NUL-terminated UTF-8 string borrowed for this call.
#[no_mangle]
pub unsafe extern "C" fn reader_ios_floating_delay_ms(
    text: *const c_char,
    speed: i32,
    image_seconds: i32,
    after_manual_turn: bool,
) -> u64 {
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    reader_core::floating::PageTiming::from(text.as_ref()).delay_ms(
        speed,
        image_seconds,
        after_manual_turn,
    )
}

#[no_mangle]
pub extern "C" fn reader_ios_stop_nearby() {
    nearby::stop();
}

#[cfg(test)]
static TEST_SESSION_LOCK: Mutex<()> = Mutex::new(());
static BOOK: Mutex<Option<(String, String, Arc<EpubBook>)>> = Mutex::new(None);
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key].as_str().ok_or_else(|| format!("Missing {key}"))
}
fn number(v: &Value, key: &str) -> Result<usize, String> {
    v[key]
        .as_u64()
        .and_then(|x| usize::try_from(x).ok())
        .ok_or_else(|| format!("Invalid {key}"))
}
fn entry(root: &str, id: &str) -> Result<BookEntry, String> {
    // Save and chapter requests target one already-open book. Full catalog
    // migration belongs to shelf loading or recovery of a legacy entry.
    if let Ok(snapshot) = Library::read_snapshot(root) {
        let item = snapshot
            .books
            .into_iter()
            .find(|b| b.id == id)
            .ok_or("Book is no longer in the library")?;
        let managed = PathBuf::from(root).join("books").join(format!("{id}.epub"));
        if uuid::Uuid::parse_str(id).is_ok()
            && managed == std::path::Path::new(&item.path)
            && managed.is_file()
            && managed.with_extension("json").is_file()
        {
            return Ok(item);
        }
    }
    Library::load_from(root)?
        .books
        .into_iter()
        .find(|b| b.id == id)
        .ok_or("Book is no longer in the library".into())
}
struct ImportScratch(PathBuf);
impl Drop for ImportScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn entry_value(_root: &str, entry: &BookEntry) -> Value {
    let mut value = json!(entry);
    // Legacy cover_path remains decodable; shelf images are requested separately.
    value["cover_path"] = Value::Null;
    value
}
fn book(root: &str, entry: &BookEntry) -> Result<Arc<EpubBook>, String> {
    let mut cached = BOOK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((r, id, b)) = &*cached {
        if r == root && id == &entry.id {
            return Ok(b.clone());
        }
    }
    let parsed = EpubBook::open_cached(
        &entry.path,
        &PathBuf::from(root).join(".cache/chapter-index"),
    )?;
    reader_core::open_operation::check()?;
    if parsed.chapters.is_empty() {
        return Err("EPUB has no readable chapters".into());
    }
    let parsed = Arc::new(parsed);
    *cached = Some((root.into(), entry.id.clone(), parsed.clone()));
    Ok(parsed)
}
static OPEN_OPERATIONS: std::sync::LazyLock<reader_core::open_operation::Registry> =
    std::sync::LazyLock::new(Default::default);

fn dispatch(v: Value) -> Result<Value, String> {
    // Control messages validate their namespace without doing disk IO or
    // acquiring the mutation lock held by the worker they may cancel.
    if !PathBuf::from(field(&v, "root")?).is_absolute() || !valid_device_id(field(&v, "device")?) {
        return Err("Invalid storage or device identifier".into());
    }
    match v["op"].as_str() {
        Some("image_transport") => image_transport::command(&v),
        // These never queue behind DATA_LOCK, BOOK, or a chapter's decode lock.
        Some("begin_open") => Ok(json!(OPEN_OPERATIONS.begin()?)),
        Some("cancel_open") => {
            OPEN_OPERATIONS.cancel(v["token"].as_u64().ok_or("Invalid opening identifier")?);
            Ok(json!(true))
        }
        Some("finish_open") => {
            OPEN_OPERATIONS.finish(v["token"].as_u64().ok_or("Invalid opening identifier")?);
            Ok(json!(true))
        }
        Some("open" | "chapter") if v.get("open_token").is_some() => {
            let token = OPEN_OPERATIONS.token(
                v["open_token"]
                    .as_u64()
                    .ok_or("Invalid opening identifier")?,
            )?;
            token.run(|| dispatch_inner(v))
        }
        _ => dispatch_inner(v),
    }
}
fn dispatch_inner(v: Value) -> Result<Value, String> {
    let root = field(&v, "root")?;
    let device = field(&v, "device")?;
    if !PathBuf::from(root).is_absolute() || !valid_device_id(device) {
        return Err("Invalid storage or device identifier".into());
    }
    std::fs::create_dir_all(root).map_err(|_| "Cannot create library storage")?;
    match field(&v, "op")? {
        "txt_analyze" => txt_import::analyze(&v),
        "txt_lines" => txt_import::lines(&v),
        "txt_convert" => txt_import::convert(root, device, &v),
        "backup" if v["action"].as_str() == Some("status") => {
            reader_core::backup::command(root, &v)
        }
        "shelf_cover" => {
            let id = field(&v, "id")?;
            // Snapshot lookup is brief. Cover decompression must not hold the
            // mutation lock, reader cache, or the Swift CoreStore actor.
            let book = {
                let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                Library::read_snapshot(root)?
                    .books
                    .into_iter()
                    .find(|book| book.id == id)
                    .ok_or("Book is no longer in the library")?
            };
            let bytes = reader_core::library::covers::thumbnail(
                std::path::Path::new(&book.path),
                &PathBuf::from(root).join(".cache/shelf-covers-v1"),
            );
            Ok(json!({"data": bytes.map(|data| reader_core::base64_encode(&data))}))
        }
        "book_share" => {
            let request = v["request"].clone();
            if request["op"].as_str() == Some("accept") {
                let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                reader_core::book_share::dispatch(root, request)
            } else {
                reader_core::book_share::dispatch(root, request)
            }
        }
        "peer_state" | "peer_start" | "peer_connect" | "peer_remove" => {
            nearby::dispatch(root, device, &v)
        }
        "csc_samples" => {
            let entry = entry(root, field(&v, "id")?)?;
            let cfg =
                Library::load_book_config(root, &entry.id)?.ok_or("Missing book configuration")?;
            Ok(json!(reader_core::csc::contribution::samples(
                book(root, &entry)?.as_ref(),
                &cfg
            )?))
        }
        "csc_submit" => {
            let samples: Vec<reader_core::csc::contribution::Sample> =
                serde_json::from_value(v["samples"].clone())
                    .map_err(|_| "Invalid contribution samples")?;
            Ok(json!(reader_core::csc::contribution::submit(
                field(&v, "token")?,
                &samples
            )?))
        }
        "reading_service" => {
            let request =
                serde_json::from_value(v.clone()).map_err(|_| "Invalid service request")?;
            reader_core::reading_services::query(&request).map(Value::String)
        }
        "sync_status" => Ok(json!(reader_core::github_sync::sync_meter(root))),
        "sync" => {
            let epoch = v["epoch"].as_u64().ok_or("Missing session epoch")?;
            let token = field(&v, "token")?.to_owned();
            let owner = field(&v, "owner")?.to_owned();
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
                if epoch != session.epoch {
                    return Err("Sync cancelled".into());
                }
                if session.active.is_some() {
                    return Err("Sync is already running".into());
                }
                session.active = Some(cancel.clone());
                session.pending = None;
            }
            let mut reset = ActiveReset {
                cancel: cancel.clone(),
                armed: true,
            };
            let request = reader_core::github_sync::mobile::SyncRequest {
                token,
                owner,
                cancel: cancel.clone(),
                count_contributions: v["count_contributions"].as_bool().unwrap_or(false),
                phase: match v["phase"].as_str().unwrap_or("progress") {
                    "progress" => reader_core::github_sync::SyncPhase::Progress,
                    "books" => reader_core::github_sync::SyncPhase::Books,
                    _ => return Err("Invalid sync phase".into()),
                },
                retry_failed: v["retry_failed"].as_bool().unwrap_or(false),
            };
            let result = sync::run(root, device, request);
            let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            let result = match result {
                Ok(value) if session.epoch == epoch && !cancel.load(Ordering::SeqCst) => value,
                stale => {
                    // Keep the active slot until cleanup finishes, without holding up
                    // foreground transitions that need the session mutex.
                    drop(session);
                    sync::discard_staging(root);
                    return Err(stale.err().unwrap_or_else(|| "Sync cancelled".into()));
                }
            };
            reset.armed = false;
            session.active = None;
            session.pending = Some(Pending {
                epoch,
                root: root.into(),
                device: device.into(),
                result,
            });
            Ok(json!({"epoch":epoch}))
        }
        "apply_sync" => {
            let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            let epoch = v["epoch"].as_u64().ok_or("Missing session epoch")?;
            if epoch != session.epoch {
                return Err("Sync cancelled".into());
            }
            let pending = session.pending.take().ok_or("No prepared sync")?;
            if pending.epoch != epoch || pending.root != root || pending.device != device {
                return Err("Stale sync result".into());
            }
            // Retain exclusive ownership of staging while releasing SESSION.
            // A UI cancellation must never wait for DATA_LOCK or EPUB validation.
            let cancel = Arc::new(AtomicBool::new(false));
            session.active = Some(cancel.clone());
            drop(session);
            let _reset = ActiveReset {
                cancel: cancel.clone(),
                armed: true,
            };
            sync::apply(
                &cancel,
                root,
                device,
                pending.result,
                v["open_path"].as_str().unwrap_or(""),
            )
        }
        op => {
            let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            match op {
                "closed" => {
                    nearby::closed();
                    Ok(json!({"ok":true}))
                }
                "annotations" => annotations::dispatch(root, &v),
                "annotation_tools" => reader_core::annotations::command(root, &v),
                "backup" => reader_core::backup::command(root, &v),
                "activity_checkpoint" | "activity_report" => {
                    reader_core::reading_activity::dispatch(root, device, &v)
                }
                "remove" => annotations::remove(root, &v),
                "archive" => reader_core::library::archive::dispatch(root, &v),
                "categories" => reader_core::library::categories::command(root, &v),
                "rename" => {
                    let mut library = Library::load_from(root)?;
                    let renamed =
                        library.rename_book(root, field(&v, "id")?, field(&v, "title")?)?;
                    Ok(entry_value(root, &renamed))
                }
                "export_books" => {
                    let ids = v["ids"]
                        .as_array()
                        .filter(|ids| !ids.is_empty())
                        .ok_or("No books selected")?;
                    let books = ids
                        .iter()
                        .map(|id| entry(root, id.as_str().ok_or("Invalid book identifier")?))
                        .collect::<Result<Vec<_>, String>>()?;
                    let directory = PathBuf::from(field(&v, "directory")?);
                    if !directory.is_absolute() {
                        return Err("Invalid export directory".into());
                    }
                    let mode = reader_core::export::ExportMode::parse(
                        v["mode"].as_str().unwrap_or("original"),
                    )?;
                    let paths =
                        reader_core::export::export_selection(root, &books, &directory, mode)?;
                    Ok(json!(paths))
                }
                "library" => Ok(json!(Library::load_from(root)?
                    .books
                    .iter()
                    .map(|entry| entry_value(root, entry))
                    .collect::<Vec<_>>())),
                "import" => {
                    let path = field(&v, "path")?;
                    // Admission is separate from per-chunk and decoded-payload bounds.
                    if std::fs::metadata(path)
                        .map_err(|_| "Cannot read selected file")?
                        .len()
                        > reader_core::cloud_sync::MAX_DOCUMENT_BYTES
                    {
                        return Err("EPUB exceeds the local 1 GiB limit".into());
                    }
                    // Do not derive a managed UUID from a user-supplied filename.
                    // Copy a bounded, validated snapshot first; an external file named
                    // after an existing book must never overwrite that book.
                    use std::io::Read;
                    let scratch = ImportScratch(
                        PathBuf::from(root)
                            .join(format!(".epub-import-{}.tmp", uuid::Uuid::new_v4())),
                    );
                    let source =
                        std::fs::File::open(path).map_err(|_| "Cannot read selected file")?;
                    let mut target = std::fs::File::create(&scratch.0)
                        .map_err(|_| "Cannot copy EPUB into library storage")?;
                    let size = std::io::copy(
                        &mut source.take(reader_core::cloud_sync::MAX_DOCUMENT_BYTES + 1),
                        &mut target,
                    )
                    .map_err(|_| "Cannot copy EPUB into library storage")?;
                    if size > reader_core::cloud_sync::MAX_DOCUMENT_BYTES {
                        return Err("EPUB exceeds the local 1 GiB limit".into());
                    }
                    target
                        .sync_all()
                        .map_err(|_| "Cannot copy EPUB into library storage")?;
                    drop(target);
                    let (e, parsed) =
                        Library::load_from(root)?.import_epub(root, &scratch.0, None, 0, None)?;
                    // Validation already parsed these exact, hash-checked bytes.
                    // Opening the newly imported book must not parse it again.
                    *BOOK.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some((root.into(), e.id.clone(), Arc::new(parsed)));
                    Ok(entry_value(root, &e))
                }
                "native_link" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let parsed = book(root, &e)?;
                    serde_json::to_value(
                        parsed.native_link(number(&v, "chapter")?, field(&v, "href")?),
                    )
                    .map_err(|e| e.to_string())
                }
                "native_note" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let parsed = book(root, &e)?;
                    let href = field(&v, "href")?;
                    if href.len() > 8192 {
                        return Err("Invalid note reference".into());
                    }
                    serde_json::to_value(parsed.native_note(number(&v, "chapter")?, href))
                        .map_err(|e| e.to_string())
                }
                "native_presentation" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let parsed = book(root, &e)?;
                    let index = number(&v, "chapter")?;
                    let chapter = parsed.chapter(index)?;
                    let events: Vec<reader_core::epub::native::NativeEvent> =
                        serde_json::from_value(v["events"].clone())
                            .map_err(|_| "Invalid events")?;
                    let policy = serde_json::from_value(v["policy"].clone())
                        .map_err(|_| "Invalid style policy")?;
                    serde_json::to_value(chapter.native_document.present(
                        policy,
                        v["scripts"].as_bool().unwrap_or(true),
                        &events,
                    ))
                    .map_err(|e| e.to_string())
                }
                "open" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let parsed = book(root, &e)?;
                    reader_core::open_operation::check()?;
                    let mut library = Library::load_from(root)?;
                    library.set_last_opened(root, &e.path, reader_core::now_millis())?;
                    let journal = SyncJournal::load(root, device);
                    journal.save(root)?;
                    let e = entry(root, &e.id)?;
                    nearby::opened(root, &e.path);
                    Ok(json!({"entry":entry_value(root,&e),
                        "chapters":parsed.chapters.iter().map(|ch| json!({"title":ch.title,"blocks":[]})).collect::<Vec<_>>(),
                        "chapter_loading":true,"toc":parsed.toc,
                        "cover":parsed.cover_data.as_ref().map(|d| reader_core::base64_encode(d))}))
                }
                "chapter_cache_stats" => {
                    let entry = entry(root, field(&v, "id")?)?;
                    let stats = book(root, &entry)?.chapter_cache_stats();
                    Ok(json!({"resident":stats.0,"body_loads":stats.1,"index_probes":stats.2}))
                }
                "chapter" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let parsed = book(root, &e)?;
                    let index = number(&v, "chapter")?;
                    image_transport::chapter(&parsed, index, None)
                }

                "save" => {
                    let e = entry(root, field(&v, "id")?)?;
                    let b = book(root, &e)?;
                    let (chapter, block, offset) = (
                        number(&v, "chapter")?,
                        number(&v, "block")?,
                        number(&v, "char_offset")?,
                    );
                    let location = ReaderLocation {
                        chapter,
                        block,
                        char_offset: offset,
                    };
                    location.validate(&b)?;
                    reader_core::cloud_progress::commit_local(
                        root,
                        device,
                        &e.path,
                        location,
                        Some(b.chapters[chapter].title.clone()),
                        v["edited_at"].as_u64(),
                    )?;
                    let saved = entry(root, &e.id)?;
                    Ok(entry_value(root, &saved))
                }
                _ => Err("Unknown core operation".into()),
            }
        }
    }
}
/// Input is borrowed for this call. Result is owned and MUST be freed once.
/// Submit a UTF-8 JSON request; release the returned owned string with `reader_ios_free`.
///
/// # Safety
/// `input` must point to a readable, NUL-terminated UTF-8 string that remains
/// valid for the duration of this call. A null pointer is accepted as an error.
#[no_mangle]
pub unsafe extern "C" fn reader_ios_request(input: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if input.is_null() {
            return Err("Null request".into());
        }
        let input = unsafe { CStr::from_ptr(input) }
            .to_str()
            .map_err(|_| "Invalid UTF-8 request")?;
        if input.len() > 1024 * 1024 {
            return Err("Request exceeds size limit".into());
        }
        dispatch(serde_json::from_str(input).map_err(|_| "Invalid JSON request")?)
    })
    .unwrap_or_else(|_| Err("Reader core failed".into()));
    let value = match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    };
    CString::new(value.to_string())
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}
/// Release a response allocated by `reader_ios_request`.
///
/// # Safety
/// `value` must be null or a still-owned pointer returned by this library.
/// Free each non-null response exactly once; never free a borrowed pointer.
#[no_mangle]
pub unsafe extern "C" fn reader_ios_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}
#[no_mangle]
pub extern "C" fn reader_ios_epoch() -> u64 {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).epoch
}
#[no_mangle]
pub extern "C" fn reader_ios_cancel_sync() {
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    session.epoch = session.epoch.wrapping_add(1);
    // The next sync cleans abandoned staging on its worker, before downloading.
    let pending = session.pending.take();
    if let Some(cancel) = &session.active {
        cancel.store(true, Ordering::SeqCst);
    }
    drop(session);
    drop(pending);
}

#[cfg(test)]
mod tests {
    use super::TEST_SESSION_LOCK as TEST_LOCK;
    use super::*;
    #[test]
    fn corrupt_catalog_returns_an_error_envelope_then_recovers_a_valid_backup() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let catalog = dir.path().join("library.json");
        std::fs::write(&catalog, b"damaged").unwrap();
        assert_eq!(request(root, "library", json!({}))["ok"], false);
        assert_eq!(std::fs::read(&catalog).unwrap(), b"damaged");
        std::fs::write(
            reader_core::storage::backup_path(&catalog),
            b"{\"books\":[]}",
        )
        .unwrap();
        let recovered = request(root, "library", json!({}));
        assert_eq!(recovered["ok"], true);
        assert_eq!(recovered["result"], json!([]));
        assert!(std::fs::read_dir(dir.path()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".corrupt.")));
    }

    fn request(root: &str, op: &str, extra: Value) -> Value {
        let mut v = json!({"root":root,"device":"ios-test","op":op});
        if let Some(fields) = extra.as_object() {
            for (k, value) in fields {
                v[k] = value.clone();
            }
        }
        let input = CString::new(v.to_string()).unwrap();
        unsafe {
            let output = reader_ios_request(input.as_ptr());
            assert!(!output.is_null());
            let result = serde_json::from_str(CStr::from_ptr(output).to_str().unwrap()).unwrap();
            reader_ios_free(output);
            result
        }
    }
    #[test]
    fn opening_cancellation_bypasses_mutation_lock_and_expires_without_poisoning_books() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let imported = request(root, "import", json!({"path":fixture(root)}));
        assert_eq!(imported["ok"], true, "{imported}");
        let id = imported["result"]["id"].as_str().unwrap();
        let token = request(root, "begin_open", json!({}))["result"]
            .as_u64()
            .unwrap();
        let lock = DATA_LOCK.lock().unwrap();
        let own_root = root.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send(request(&own_root, "cancel_open", json!({"token":token})))
                .unwrap()
        });
        let cancelled = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(lock);
        worker.join().unwrap();
        assert_eq!(
            cancelled.unwrap()["result"],
            true,
            "Cancellation queued behind the mutation lock"
        );
        let rejected = request(root, "open", json!({"id":id,"open_token":token}));
        assert_eq!(rejected["error"], reader_core::open_operation::CANCELLED);
        request(root, "finish_open", json!({"token":token}));
        assert_eq!(
            request(root, "open", json!({"id":id,"open_token":token}))["ok"],
            false
        );
        assert_eq!(request(root, "open", json!({"id":id}))["ok"], true);
        assert_eq!(
            request(root, "chapter", json!({"id":id,"chapter":0}))["ok"],
            true
        );
    }
    fn fixture(root: &str) -> PathBuf {
        let text = PathBuf::from(root).join("fixture.txt");
        std::fs::write(&text,"第一章 开始\n中文 😀 e\u{301} 测试。\n第二章 回读\n继续阅读。\n第三章 结束\n最后一章。").unwrap();
        reader_core::txt::convert_txt_to_epub(&text, &PathBuf::from(root), &Default::default())
            .unwrap()
            .epub_path
    }
    #[test]
    fn imported_book_and_repeated_reads_share_the_same_parsed_publication() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let source = fixture(root);
        let imported = request(root, "import", json!({"path":source}));
        assert_eq!(imported["ok"], true, "{imported}");
        let id = imported["result"]["id"].as_str().unwrap();
        let cached = BOOK.lock().unwrap().as_ref().unwrap().2.clone();
        let entry = entry(root, id).unwrap();
        let first = book(root, &entry).unwrap();
        let second = book(root, &entry).unwrap();
        assert!(Arc::ptr_eq(&cached, &first));
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!first.chapters.is_empty());
    }
    #[test]
    fn body_links_resolve_book_local_targets_without_opening_external_resources() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let imported = request(
            root,
            "import",
            json!({"path":concat!(env!("CARGO_MANIFEST_DIR"),"/../core/tests/fixtures/native-typography.epub")}),
        );
        assert_eq!(imported["ok"], true, "{imported}");
        let id = imported["result"]["id"].as_str().unwrap();
        let linked = request(
            root,
            "native_link",
            json!({"id":id,"chapter":0,"href":"notes.xhtml#n%E4%B8%80"}),
        );
        assert_eq!(linked["ok"], true, "{linked}");
        assert!(linked["result"]["chapter"].as_u64().unwrap() > 0);
        for href in [
            "https://example.org",
            "file:///etc/passwd",
            "notes.xhtml#missing",
        ] {
            let result = request(
                root,
                "native_link",
                json!({"id":id,"chapter":0,"href":href}),
            );
            assert_eq!(result["ok"], true, "{result}");
            assert!(result["result"].is_null(), "{result}");
        }
    }

    #[test]
    fn large_shelf_returns_catalog_without_extracting_or_parsing_books() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let directory = dir.path().join("books");
        std::fs::create_dir_all(&directory).unwrap();
        let mut entries = Vec::new();
        for n in 0..500 {
            let id = format!("00000000-0000-4000-8000-{n:012}");
            let path = directory.join(format!("{id}.epub"));
            // A catalog load must not open/parse this intentionally invalid EPUB.
            std::fs::write(&path, b"not a ZIP").unwrap();
            std::fs::write(directory.join(format!("{id}.json")), b"{}").unwrap();
            entries.push(json!({"id":id,"title":format!("Book {n}"),"path":path,
                "last_chapter":0,"last_opened":1}));
        }
        std::fs::write(
            dir.path().join("library.json"),
            json!({"books":entries}).to_string(),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let reply = request(root, "library", json!({}));
        assert_eq!(reply["ok"], true, "{reply}");
        let books = reply["result"].as_array().unwrap();
        assert_eq!(books.len(), 500);
        assert!(books.iter().all(|book| book["cover_path"].is_null()));
        assert_eq!(
            std::fs::read_dir(&directory).unwrap().count(),
            1000,
            "catalog eagerly wrote covers"
        );
        assert!(!dir.path().join(".cache").exists());
        println!(
            "500-book iOS catalog without cover work: {:?}",
            started.elapsed()
        );
        assert_eq!(
            request(root, "shelf_cover", json!({"id":books[0]["id"]}))["ok"],
            true
        );
        assert_eq!(
            request(root, "shelf_cover", json!({"id":"unknown"}))["ok"],
            false
        );
    }
    #[test]
    fn annotations_roundtrip_unicode_validation_and_local_batch_delete_preserve_external_source() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let source = fixture(root);
        let e = request(root, "import", json!({"path":source}))["result"].clone();
        let id = e["id"].as_str().unwrap();
        let parsed = book(root, &entry(root, id).unwrap()).unwrap();
        let (chapter, block) = (0..parsed.chapters.len())
            .find_map(|c| {
                let ch = parsed.chapter(c).unwrap();
                ch.blocks
                    .iter()
                    .enumerate()
                    .find_map(|(b, block)| match block {
                        reader_core::epub::ContentBlock::Paragraph { spans, .. }
                            if spans.iter().any(|s| s.text.contains('😀')) =>
                        {
                            Some((c, b))
                        }
                        _ => None,
                    })
            })
            .unwrap();
        assert_eq!(
            request(
                root,
                "save",
                json!({"id":id,"chapter":chapter,"block":block,"char_offset":4})
            )["ok"],
            true
        );
        let added = request(
            root,
            "annotations",
            json!({"id":id,"action":"highlight","chapter":chapter,"start_block":block,"start_offset":0,"end_block":block,"end_offset":4,"color":"Blue","note":"测试笔记"}),
        );
        assert_eq!(added["ok"], true, "{added}");
        let hid = added["result"]["highlights"][0]["id"].as_str().unwrap();
        assert_eq!(
            request(root, "annotations", json!({"id":id}))["result"]["notes"][0]["content"],
            "测试笔记"
        );
        assert_eq!(
            request(
                root,
                "annotations",
                json!({"id":id,"action":"highlight","chapter":chapter,"start_block":block,"start_offset":4,"end_block":block,"end_offset":0})
            )["ok"],
            false
        );
        assert_eq!(
            request(
                root,
                "annotations",
                json!({"id":id,"action":"delete","highlight_id":hid})
            )["result"]["highlights"],
            json!([])
        );
        assert_eq!(
            Library::read_book_config(root, id)
                .unwrap()
                .last_char_offset,
            4
        );
        assert_eq!(
            request(root, "remove", json!({"ids":[id,"unknown"]}))["ok"],
            false
        );
        assert!(std::path::Path::new(e["path"].as_str().unwrap()).exists());
        assert_eq!(request(root, "remove", json!({"ids":[id]}))["ok"], true);
        assert!(source.exists());
        assert!(Library::load_from(root).unwrap().books.is_empty());
        assert!(PathBuf::from(root)
            .join("deleted-local-books.json")
            .exists());
    }
    #[test]
    fn ffi_rejects_null_and_invalid_utf8_and_returns_owned_errors() {
        let _test = TEST_LOCK.lock().unwrap();
        unsafe {
            for input in [std::ptr::null(), [0xffu8, 0].as_ptr().cast()] {
                let output = reader_ios_request(input);
                assert!(!output.is_null());
                let value: Value =
                    serde_json::from_str(CStr::from_ptr(output).to_str().unwrap()).unwrap();
                assert_eq!(value["ok"], false);
                reader_ios_free(output);
            }
            reader_ios_free(std::ptr::null_mut());
        }
    }
    #[test]
    fn share_export_uses_renamed_title_and_rejects_missing_selection() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let source = fixture(root);
        let imported = request(root, "import", json!({"path":source}))["result"].clone();
        let id = imported["id"].as_str().unwrap();
        let renamed = request(root, "rename", json!({"id":id,"title":"中文 分享测试"}));
        assert_eq!(renamed["ok"], true, "{renamed}");
        assert_eq!(renamed["result"]["path"], imported["path"]);
        let directory = dir.path().join("exports");
        let exported = request(
            root,
            "export_books",
            json!({"ids":[id], "directory":directory}),
        );
        assert_eq!(exported["ok"], true, "{exported}");
        let path = PathBuf::from(exported["result"][0].as_str().unwrap());
        assert_eq!(path.file_name().unwrap(), "中文 分享测试.epub");
        assert_eq!(
            std::fs::read(path).unwrap(),
            std::fs::read(imported["path"].as_str().unwrap()).unwrap()
        );
        let empty = request(
            root,
            "export_books",
            json!({"ids":[], "directory":directory}),
        );
        assert_eq!(empty["ok"], false);
        let missing = request(
            root,
            "export_books",
            json!({"ids":["missing"], "directory":directory}),
        );
        assert_eq!(missing["ok"], false);
    }
    #[test]
    fn import_owned_epub_reopen_scalar_progress_and_deduplicate_without_reset() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let path = fixture(root);
        let imported = request(root, "import", json!({"path":path}));
        assert_eq!(imported["ok"], true, "{imported}");
        let id = imported["result"]["id"].as_str().unwrap();
        assert!(PathBuf::from(imported["result"]["path"].as_str().unwrap())
            .starts_with(dir.path().join("books")));
        let opened = request(root, "open", json!({"id":id}));
        assert_eq!(opened["ok"], true);
        let chapters = opened["result"]["chapters"].as_array().unwrap();
        let (chapter, block) = (0..chapters.len())
            .find_map(|chapter| {
                let response = request(root, "chapter", json!({"id":id,"chapter":chapter}));
                response["result"]["blocks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|block| {
                        block["spans"].as_array().is_some_and(|spans| {
                            spans
                                .iter()
                                .any(|s| s["text"].as_str().unwrap().contains('😀'))
                        })
                    })
                    .map(|block| (chapter, block["core_block"].as_u64().unwrap() as usize))
            })
            .unwrap();
        assert_eq!(
            request(
                root,
                "save",
                json!({"id":id,"chapter":chapter,"block":block,"char_offset":4})
            )["ok"],
            true
        );
        // Reopen the persistent files, not the Swift prototype's UserDefaults.
        let saved = Library::load_from(root).unwrap().books[0].clone();
        assert_eq!(
            (saved.last_chapter, saved.last_block, saved.last_char_offset),
            (chapter, block, 4)
        );
        let journal = SyncJournal::load(root, "ios-test");
        let p = journal.own.progress.values().next().unwrap();
        assert_eq!(p.char_offset, 4);
        assert_eq!(
            request(
                root,
                "save",
                json!({"id":id,"chapter":chapter,"block":block,"char_offset":9999})
            )["ok"],
            false
        );
        assert_eq!(
            request(root, "import", json!({"path":path}))["result"]["id"],
            id
        );
        assert_eq!(Library::load_from(root).unwrap().books.len(), 1);
        assert_eq!(
            Library::load_from(root).unwrap().books[0].last_char_offset,
            4
        );
        // Source may disappear: the app has its own copy.
        std::fs::remove_file(path).unwrap();
        *BOOK.lock().unwrap() = None;
        assert_eq!(request(root, "open", json!({"id":id}))["ok"], true);
        let old_hash = EpubBook::file_hash(&saved.path).unwrap();
        let other_text = dir.path().join("different.txt");
        std::fs::write(
            &other_text,
            "第一章 新书\n独立的正文内容。\n第二章 后续\n另一本书。",
        )
        .unwrap();
        let other =
            reader_core::txt::convert_txt_to_epub(&other_text, dir.path(), &Default::default())
                .unwrap();
        let incoming = dir.path().join("incoming");
        std::fs::create_dir(&incoming).unwrap();
        let collision = incoming.join(format!("{id}.epub"));
        std::fs::copy(other.epub_path, &collision).unwrap();
        let second = request(root, "import", json!({"path":collision}));
        assert_eq!(second["ok"], true);
        assert_ne!(second["result"]["id"], id);
        assert_eq!(EpubBook::file_hash(&saved.path).unwrap(), old_hash);
        let invalid = dir.path().join("bad.epub");
        std::fs::write(&invalid, "not EPUB").unwrap();
        assert_eq!(
            request(root, "import", json!({"path":invalid}))["ok"],
            false
        );
        assert_eq!(Library::load_from(root).unwrap().books.len(), 2);
    }
    #[test]
    fn open_returns_only_catalog_and_single_chapters_keep_coordinates() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let imported = request(
            root,
            "import",
            json!({"path":concat!(env!("CARGO_MANIFEST_DIR"),"/../core/tests/fixtures/native-typography.epub")}),
        );
        assert_eq!(imported["ok"], true);
        let id = imported["result"]["id"].as_str().unwrap();
        let opened = request(root, "open", json!({"id":id}));
        assert_eq!(opened["ok"], true);
        assert_eq!(opened["result"]["chapter_loading"], true);
        assert!(opened["result"]["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .all(|ch| ch["blocks"].as_array().unwrap().is_empty()));
        let chapter = request(root, "chapter", json!({"id":id,"chapter":0}));
        assert_eq!(chapter["ok"], true);
        let blocks = chapter["result"]["blocks"].as_array().unwrap();
        assert!(!blocks.is_empty());
        assert!(blocks.iter().all(|block| block["core_block"].is_number()
            && block["core_char_offset"].is_number()
            && block.get("native_style").is_none()));
        assert_eq!(
            request(root, "chapter", json!({"id":id,"chapter":999999}))["ok"],
            false
        );
    }
    #[test]
    fn an_unwind_cannot_leave_sync_permanently_busy() {
        let _test = TEST_LOCK.lock().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        SESSION.lock().unwrap().active = Some(cancel.clone());
        let result = std::panic::catch_unwind(|| {
            let _reset = ActiveReset {
                cancel,
                armed: true,
            };
            panic!("synthetic worker failure");
        });
        assert!(result.is_err());
        assert!(SESSION.lock().unwrap().active.is_none());
    }
    #[test]
    fn stale_epoch_stops_network_and_cannot_apply_after_cancel() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let old = reader_ios_epoch();
        reader_ios_cancel_sync();
        let result = request(
            root,
            "sync",
            json!({"token":"test-only","owner":"test","epoch":old}),
        );
        assert_eq!(result["ok"], false);
        assert_eq!(result["error"], "Sync cancelled");
        assert_eq!(
            request(root, "apply_sync", json!({"epoch":old}))["ok"],
            false
        );
        // Missing credentials must not leave the active guard permanently busy.
        assert_eq!(
            request(root, "sync", json!({"epoch":reader_ios_epoch()}))["ok"],
            false
        );
        assert!(SESSION.lock().unwrap().active.is_none());
    }
    #[test]
    fn txt_preview_manual_boundaries_and_import_use_normal_library_admission() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let path = dir.path().join("sample.txt");
        let text = "第一章 起点\n正文很短也不能丢。\n\n§ 新式标题 §\n完整的第二段正文。";
        std::fs::write(&path, text).unwrap();
        let lines = request(root, "txt_lines", json!({"path":path,"query":"新式"}));
        assert_eq!(lines["ok"], true);
        let line = lines["result"][0]["line_start"].as_u64().unwrap();
        let preview = request(
            root,
            "txt_analyze",
            json!({"path":path,"use_heuristic":false,"included_lines":[line]}),
        );
        assert_eq!(preview["result"]["heading_count"], 2);
        let imported = request(
            root,
            "txt_convert",
            json!({"path":path,"title":"TXT 测试","use_heuristic":false,"included_lines":[line]}),
        );
        assert_eq!(imported["ok"], true, "{imported}");
        assert_eq!(imported["result"]["chapter_count"], 2);
        assert_eq!(
            request(root, "library", json!({}))["result"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let opened = request(
            root,
            "open",
            json!({"id":imported["result"]["entry"]["id"]}),
        );
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(!std::fs::read_dir(root).unwrap().any(|p| p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".txt-import-")));
    }
    #[test]
    fn txt_invalid_rule_and_stale_selection_do_not_change_the_library() {
        let _test = TEST_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let path = dir.path().join("bad.txt");
        std::fs::write(&path, "第一章 开始\n正文。").unwrap();
        for fields in [
            json!({"path":path,"custom_regex":"["}),
            json!({"path":path,"included_lines":[99999]}),
            json!({"path":path,"excluded_lines":[-1]}),
        ] {
            let result = request(root, "txt_convert", fields);
            assert_eq!(result["ok"], false, "{result}");
        }
        assert_eq!(request(root, "library", json!({}))["result"], json!([]));
        assert!(!std::fs::read_dir(root).unwrap().any(|p| p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".txt-import-")));
    }
}
