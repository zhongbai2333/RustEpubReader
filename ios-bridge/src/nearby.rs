//! Foreground PIN adapter. Network sessions work in isolated snapshots; only a
//! live generation may apply validated books/progress to the actual library.
use super::DATA_LOCK;
use reader_core::{cloud_sync::SyncJournal, epub::EpubBook, library::Library, sharing::*};
use serde_json::{json, Value};
use std::{
    net::{Shutdown, SocketAddr, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
static OPEN: Mutex<Option<(String, String)>> = Mutex::new(None);
pub fn opened(root: &str, path: &str) {
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((root.into(), path.into()));
}
pub fn closed() {
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
#[derive(Default)]
struct Session {
    epoch: u64,
    stop: Option<Arc<AtomicBool>>,
    streams: Vec<TcpStream>,
    address: String,
    status: String,
    result: Option<Value>,
}
static SESSION: Mutex<Session> = Mutex::new(Session {
    epoch: 0,
    stop: None,
    streams: Vec::new(),
    address: String::new(),
    status: String::new(),
    result: None,
});
pub fn stop() {
    let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    s.epoch = s.epoch.wrapping_add(1);
    if let Some(flag) = s.stop.take() {
        flag.store(true, Ordering::SeqCst);
    }
    for stream in s.streams.drain(..) {
        let _ = stream.shutdown(Shutdown::Both);
    }
    s.address.clear();
    s.result = None;
    s.status = "stopped".into();
}
fn current(epoch: u64) -> bool {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).epoch == epoch
}
fn commit_pairings(
    root: &str,
    epoch: u64,
    store: &PeerStore,
    baseline: &PeerStore,
) -> Result<(), String> {
    let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !current(epoch) {
        return Err("Nearby sync cancelled".into());
    }
    let bytes = std::fs::read(PathBuf::from(root).join("peers.json"))
        .map_err(|_| "Cannot read nearby identity")?;
    let mut live: PeerStore =
        serde_json::from_slice(&bytes).map_err(|_| "Cannot read nearby identity")?;
    live.merge_pairings_since(store, baseline);
    live.save(root);
    Ok(())
}
fn identity(root: &str) -> Result<PeerStore, String> {
    let store = PeerStore::load(root);
    if store.private_key_pem.is_empty()
        || store.public_key_pem.is_empty()
        || keystore::load_private_key(&store.device_id).as_deref() != Some(&store.private_key_pem)
    {
        return Err("Cannot save nearby identity".into());
    }
    Ok(store)
}
struct Snapshot {
    root: PathBuf,
    catalog: PeerCatalog,
    store: PeerStore,
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn stage_activity(root: &str, device: &str, stage: &str) -> Result<(), String> {
    let activity = reader_core::reading_activity::snapshots(root, device)?;
    // The staged store has no local writer: retain every logical activity source.
    reader_core::reading_activity::import(stage, "", &activity)
}
fn merge_activity(
    root: &str,
    device: &str,
    stage: &str,
    peer_identity: &str,
) -> Result<(), String> {
    let activity = reader_core::reading_activity::snapshots(stage, peer_identity)?;
    // Logical activity identity is independent of the pairing/keychain identity.
    reader_core::reading_activity::import(root, device, &activity)
}
fn snapshot(root: &str, device: &str) -> Result<Snapshot, String> {
    let store = {
        let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        identity(root)?
    };
    stage_snapshot(root, device, store)
}
fn stage_snapshot(root: &str, device: &str, mut store: PeerStore) -> Result<Snapshot, String> {
    store.seed_progress(root)?;
    let catalog = PeerCatalog::snapshot(root)?;
    let stage = PathBuf::from(root)
        .join("pin-staging")
        .join(uuid::Uuid::new_v4().to_string());
    let result = Snapshot {
        root: stage.clone(),
        catalog,
        store,
    };
    std::fs::create_dir_all(stage.join("books")).map_err(|_| "Cannot prepare nearby sync")?;
    stage_activity(
        root,
        device,
        stage.to_str().ok_or("Invalid nearby storage")?,
    )?;
    // Only received files live in this temporary library. Outgoing EPUBs
    // stay in the managed library and are opened on demand by PeerCatalog.
    result.store.save(stage.to_str().unwrap());
    Ok(result)
}
fn apply(
    root: &str,
    device: &str,
    epoch: u64,
    snapshot: &Snapshot,
    store: &PeerStore,
    open_path: &str,
) -> Result<Value, String> {
    // Hash the private transfer snapshot outside the live storage lock.
    // stop() must also remain responsive while waiting for a GitHub commit.
    let staged = Library::load_from(snapshot.root.to_str().unwrap())?;
    let mut incoming = Vec::new();
    for entry in staged.books {
        if !current(epoch) {
            return Err("Nearby sync cancelled".into());
        }
        let hash = EpubBook::file_hash(&entry.path)?;
        if !snapshot.catalog.contains(&hash) {
            incoming.push((entry.path, hash));
        }
    }
    let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !current(epoch) {
        return Err("Nearby sync cancelled".into());
    }
    let current_open = OPEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let open_path = current_open
        .as_ref()
        .filter(|(r, _)| r == root)
        .map(|(_, p)| p.as_str())
        .unwrap_or(open_path);
    let mut library = Library::load_from(root)?;
    let mut downloaded = 0;
    for (path, hash) in incoming {
        if !current(epoch) {
            return Err("Nearby sync cancelled".into());
        }
        // If the same file was imported during transfer, the catalog resolves
        // the duplicate. Avoid hashing the entire live shelf twice per book.
        let count = library.books.len();
        let (added, _) = library.import_epub(root, std::path::Path::new(&path), None, 0, None)?;
        if EpubBook::file_hash(&added.path).ok().as_ref() != Some(&hash) {
            return Err("Cannot save downloaded book".into());
        }
        downloaded += usize::from(library.books.len() > count);
    }
    if !current(epoch) {
        return Err("Nearby sync cancelled".into());
    }
    let mut live = identity(root)?;
    merge_activity(
        root,
        device,
        snapshot.root.to_str().unwrap(),
        &store.device_id,
    )?;
    let mut journal = SyncJournal::load(root, device);
    let mut offer = None;
    let notices = reader_core::sharing::apply_received_progress(root, store)?;
    for notice in notices {
        if notice.path == open_path {
            offer = Some(notice.record.progress.viewport_notice(&notice.path));
        }
        journal.accept(&notice.record);
    }
    live.merge_progress_versioned(&store.progress, &store.progress_versions);
    live.save(root);
    journal.save(root)?;
    Ok(json!({"uploaded":0,"downloaded":downloaded,"skipped":0,"offer":offer}))
}
fn register(epoch: u64, stream: &TcpStream) -> Result<(), String> {
    let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if s.epoch != epoch {
        return Err("Nearby sync cancelled".into());
    }
    s.streams.push(
        stream
            .try_clone()
            .map_err(|_| "Cannot connect nearby device")?,
    );
    Ok(())
}
fn validate_pin(pin: &str) -> Result<(), String> {
    if pin.len() != 4 || !pin.bytes().all(|b| b.is_ascii_digit()) {
        Err("Invalid nearby PIN".into())
    } else {
        Ok(())
    }
}
pub fn dispatch(root: &str, device: &str, v: &Value) -> Result<Value, String> {
    match v["op"].as_str().unwrap_or("") {
        "peer_state" => {
            // Reading status must not generate a keypair or prompt Keychain.
            let store: PeerStore = std::fs::read(PathBuf::from(root).join("peers.json"))
                .ok()
                .and_then(|d| serde_json::from_slice(&d).ok())
                .unwrap_or_default();
            let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            let result = s.result.take();
            Ok(
                json!({"epoch":s.epoch,"address":s.address,"status":s.status,"device_id":store.device_id,"device_name":store.device_name,"paired":store.paired,"result":result}),
            )
        }
        "peer_remove" => {
            let _guard = DATA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut store = identity(root)?;
            store.remove_paired(super::field(v, "peer_id")?);
            store.save(root);
            Ok(json!({"ok":true}))
        }
        "peer_start" => {
            let pin = super::field(v, "pin")?.to_owned();
            validate_pin(&pin)?;
            stop();
            let epoch = SESSION.lock().unwrap_or_else(|e| e.into_inner()).epoch;
            let snapshot = snapshot(root, device)?;
            let (listener, addr) = start_server(
                "0.0.0.0:0",
                root,
                "",
                &pin,
                Arc::new(Mutex::new(snapshot.store.clone())),
            )?;
            listener
                .set_nonblocking(true)
                .map_err(|_| "Cannot listen nearby devices")?;
            let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            if s.epoch != epoch {
                return Err("Nearby sync cancelled".into());
            }
            let cancel = Arc::new(AtomicBool::new(false));
            s.stop = Some(cancel.clone());
            let port = addr.rsplit(':').next().unwrap_or("");
            s.address = format!(
                "{}:{port}",
                get_local_ip().unwrap_or_else(|| "127.0.0.1".into())
            );
            s.status = "listening".into();
            drop(s);
            let root = root.to_owned();
            let device = device.to_owned();
            std::thread::spawn(move || {
                let store = Arc::new(Mutex::new(snapshot.store.clone()));
                while !cancel.load(Ordering::SeqCst) && current(epoch) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if stream.set_nonblocking(false).is_err() {
                                continue;
                            }
                            if register(epoch, &stream).is_err() {
                                break;
                            }
                            let stage = snapshot.root.to_string_lossy().into_owned();
                            let pairing_baseline =
                                store.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            let outcome = handle_client_with_books(
                                &mut stream,
                                &stage,
                                &pin,
                                store.clone(),
                                PeerBooks::Catalog(&snapshot.catalog),
                            );
                            let pairing_result = commit_pairings(
                                &root,
                                epoch,
                                &store.lock().unwrap_or_else(|e| e.into_inner()),
                                &pairing_baseline,
                            );
                            let result = if outcome.is_ok() && pairing_result.is_ok() {
                                apply(
                                    &root,
                                    &device,
                                    epoch,
                                    &snapshot,
                                    &store.lock().unwrap_or_else(|e| e.into_inner()),
                                    "",
                                )
                            } else {
                                Err("Nearby connection failed".into())
                            };
                            let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
                            if s.epoch == epoch {
                                s.status = if result.is_ok() {
                                    "synced".into()
                                } else {
                                    "failed".into()
                                };
                                s.result = result.ok();
                                s.streams.clear();
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(100))
                        }
                        Err(_) => break,
                    }
                }
            });
            Ok(json!({"ok":true}))
        }
        "peer_connect" => {
            let addr: SocketAddr = super::field(v, "address")?
                .parse()
                .map_err(|_| "Invalid nearby address")?;
            let local = match addr.ip() {
                std::net::IpAddr::V4(ip) => {
                    ip.is_private() || ip.is_loopback() || ip.is_link_local()
                }
                std::net::IpAddr::V6(ip) => {
                    ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
                }
            };
            if !local || addr.port() == 0 {
                return Err("Invalid nearby address".into());
            }
            let pin = super::field(v, "pin")?;
            let peer_id = v["peer_id"].as_str().filter(|s| !s.is_empty());
            if let Some(id) = peer_id {
                if !identity(root)?.paired.iter().any(|p| p.device_id == id) {
                    return Err("Device is no longer paired".into());
                }
            } else {
                validate_pin(pin)?;
            }
            stop();
            let epoch = SESSION.lock().unwrap_or_else(|e| e.into_inner()).epoch;
            let mut snapshot = snapshot(root, device)?;
            let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
                .map_err(|_| "Nearby connection failed")?;
            register(epoch, &stream)?;
            stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
            let stage = snapshot.root.to_str().unwrap();
            let pairing_baseline = snapshot.store.clone();
            let (mut stream, key, mut send, mut receive) = connect_with_stream(
                stream,
                &mut snapshot.store,
                stage,
                peer_id,
                if peer_id.is_some() { None } else { Some(pin) },
            )?;
            // Authentication is complete even if a later book download fails.
            // Keep its fresh PIN/UUID so retry can use the paired-device path.
            commit_pairings(root, epoch, &snapshot.store, &pairing_baseline)?;
            auto_sync_session_with_books(
                &mut stream,
                &key,
                &mut send,
                &mut receive,
                &mut snapshot.store,
                stage,
                PeerBooks::Catalog(&snapshot.catalog),
            )?;
            let result = apply(
                root,
                device,
                epoch,
                &snapshot,
                &snapshot.store,
                v["open_path"].as_str().unwrap_or(""),
            );
            let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            if s.epoch == epoch {
                s.streams.clear();
                s.status = if result.is_ok() {
                    "synced".into()
                } else {
                    "failed".into()
                };
            }
            result
        }
        _ => Err("Unknown nearby operation".into()),
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn authenticated_pair_survives_transfer_failure_but_not_cancellation() {
        let _serial = crate::TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        stop();
        let epoch = SESSION.lock().unwrap_or_else(|e| e.into_inner()).epoch;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut baseline = PeerStore::default();
        baseline.add_paired(
            "peer".into(),
            "Reader".into(),
            "old".into(),
            "old-key".into(),
        );
        baseline.save(root);
        let mut authenticated = baseline.clone();
        authenticated.add_paired(
            "peer".into(),
            "Reader".into(),
            "renewed".into(),
            "new-key".into(),
        );
        commit_pairings(root, epoch, &authenticated, &baseline).unwrap();
        // No book/progress apply follows, representing an interrupted transfer.
        let path = dir.path().join("peers.json");
        let persisted: PeerStore = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            persisted.find_paired("peer").unwrap().pairing_uuid,
            "renewed"
        );
        assert!(persisted.progress.is_empty());
        stop();
        assert!(commit_pairings(root, epoch, &baseline, &authenticated).is_err());
        let unchanged: PeerStore = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(unchanged.find_paired("peer"), persisted.find_paired("peer"));
    }
    #[test]
    fn staged_nearby_activity_uses_logical_identity_and_preserves_live_writes() {
        let live = tempfile::tempdir().unwrap();
        let root = live.path().to_str().unwrap();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../core/tests/fixtures/illustrations.epub");
        let mut library = Library::load_from(root).unwrap();
        let entry = library
            .add_or_update(
                root,
                "Book".into(),
                fixture.to_string_lossy().into_owned(),
                0,
                None,
            )
            .unwrap();
        let now = 1_700_000_120u64;
        let today = reader_core::reading_activity::date_from_days((now / 86400) as i64);
        reader_core::reading_activity::checkpoint(
            root,
            "ios-logical",
            &entry.id,
            "session",
            10,
            now,
            0,
            false,
        )
        .unwrap();
        let store = PeerStore {
            device_id: "ios-pairing".into(),
            ..Default::default()
        };
        let snapshot = stage_snapshot(root, "ios-logical", store).unwrap();
        let staging = snapshot.root.to_str().unwrap();
        assert!(snapshot
            .catalog
            .contains(&EpubBook::file_hash(&entry.path).unwrap()));
        assert!(std::fs::read_dir(snapshot.root.join("books"))
            .unwrap()
            .next()
            .is_none());
        assert!(Library::read_snapshot(staging).unwrap().books.is_empty());
        let wire = reader_core::reading_activity::snapshots(staging, "ios-pairing").unwrap();
        let logical = wire.iter().find(|s| s.device_id == "ios-logical").unwrap();
        let mut remote = logical.clone();
        remote.device_id = "android-pairing".into();
        remote
            .activity
            .values_mut()
            .next()
            .unwrap()
            .days
            .get_mut(&today)
            .unwrap()
            .reading = 20;
        reader_core::reading_activity::import(staging, "ios-pairing", &[remote]).unwrap();
        reader_core::reading_activity::checkpoint(
            root,
            "ios-logical",
            &entry.id,
            "session",
            15,
            now + 5,
            0,
            false,
        )
        .unwrap();
        merge_activity(root, "ios-logical", staging, "ios-pairing").unwrap();
        merge_activity(root, "ios-logical", staging, "ios-pairing").unwrap();
        let result =
            reader_core::reading_activity::report(root, "ios-logical", &today, None).unwrap();
        assert_eq!(result.total, 35);
        assert_eq!(result.devices, 2);
    }
}
