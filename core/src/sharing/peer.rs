//! Peer connection and management for local sharing.
use serde::{Deserialize, Serialize};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use super::crypto;
use super::protocol::*;
use crate::{base64_decode, base64_encode, now_secs};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PairedDevice {
    pub device_id: String,
    pub device_name: String,
    pub pairing_uuid: String,
    pub remote_public_key_pem: String,
    pub paired_at: u64,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct PeerStore {
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub private_key_pem: String,
    #[serde(default)]
    pub public_key_pem: String,
    pub paired: Vec<PairedDevice>,
    pub progress: Vec<ProgressEntry>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub progress_versions:
        std::collections::BTreeMap<String, crate::cloud_progress::ProgressVersion>,
}

impl PeerStore {
    pub fn load(data_dir: &str) -> Self {
        let path = PathBuf::from(data_dir).join("peers.json");
        let mut store = if let Ok(data) = std::fs::read_to_string(&path) {
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            Self {
                device_id: Uuid::new_v4().to_string(),
                device_name: hostname(),
                ..Default::default()
            }
        };
        if store.device_id.is_empty() {
            store.device_id = Uuid::new_v4().to_string();
        }
        if store.device_name.is_empty() {
            store.device_name = hostname();
        }

        // Try loading private key from OS keychain
        #[cfg(feature = "keychain")]
        {
            if store.private_key_pem.is_empty() {
                if let Some(pem) = super::keystore::load_private_key(&store.device_id) {
                    store.private_key_pem = pem;
                }
            } else {
                // Migrate: move plaintext key from JSON to keychain
                let _ =
                    super::keystore::store_private_key(&store.device_id, &store.private_key_pem);
                store.private_key_pem.clear();
                store.save(data_dir); // re-save without private key
                                      // Reload from keychain
                if let Some(pem) = super::keystore::load_private_key(&store.device_id) {
                    store.private_key_pem = pem;
                }
            }
        }

        // Generate RSA keypair on first use
        if store.private_key_pem.is_empty() || store.public_key_pem.is_empty() {
            if let Ok((priv_pem, pub_pem)) = crypto::generate_rsa_keypair() {
                store.public_key_pem = pub_pem;
                store.private_key_pem = priv_pem;
                #[cfg(feature = "keychain")]
                {
                    let _ = super::keystore::store_private_key(
                        &store.device_id,
                        &store.private_key_pem,
                    );
                }
                store.save(data_dir);
            }
        }
        store
    }

    pub fn save(&self, data_dir: &str) {
        let dir = PathBuf::from(data_dir);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("peers.json");

        #[cfg(feature = "keychain")]
        {
            // Strip private key before writing JSON
            let mut copy = self.clone();
            copy.private_key_pem.clear();
            if let Ok(json) = serde_json::to_string_pretty(&copy) {
                let _ = std::fs::write(&path, json);
            }
        }
        #[cfg(not(feature = "keychain"))]
        {
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(&path, json);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(mut perm) = std::fs::metadata(&path).map(|m| m.permissions()) {
                perm.set_mode(0o600);
                let _ = std::fs::set_permissions(&path, perm);
            }
        }
    }

    pub fn is_paired(&self, device_id: &str) -> bool {
        self.paired.iter().any(|p| p.device_id == device_id)
    }

    pub fn find_paired(&self, device_id: &str) -> Option<&PairedDevice> {
        self.paired.iter().find(|p| p.device_id == device_id)
    }

    pub fn find_paired_by_uuid(&self, uuid: &str) -> Option<&PairedDevice> {
        self.paired.iter().find(|p| p.pairing_uuid == uuid)
    }

    pub fn add_paired(
        &mut self,
        device_id: String,
        device_name: String,
        pairing_uuid: String,
        remote_public_key_pem: String,
    ) {
        // Update existing or insert new
        if let Some(p) = self.paired.iter_mut().find(|p| p.device_id == device_id) {
            p.device_name = device_name;
            p.pairing_uuid = pairing_uuid;
            p.remote_public_key_pem = remote_public_key_pem;
            p.paired_at = now_secs();
        } else {
            self.paired.push(PairedDevice {
                device_id,
                device_name,
                pairing_uuid,
                remote_public_key_pem,
                paired_at: now_secs(),
            });
        }
    }

    pub fn remove_paired(&mut self, device_id: &str) -> bool {
        let before = self.paired.len();
        self.paired.retain(|p| p.device_id != device_id);
        self.paired.len() < before
    }

    pub fn progress_version(&self, hash: &str) -> crate::cloud_progress::ProgressVersion {
        self.progress_versions
            .get(hash)
            .cloned()
            .unwrap_or_else(|| crate::cloud_progress::ProgressVersion {
                modified_ms: self
                    .progress
                    .iter()
                    .find(|p| p.book_hash == hash)
                    .map_or(0, |p| crate::cloud_recent::timestamp_millis(p.timestamp)),
                device: "legacy-lan".into(),
                legacy: true,
            })
    }

    pub fn merge_progress(&mut self, remote: &[ProgressEntry]) -> Vec<ProgressEntry> {
        self.merge_progress_versioned(remote, &Default::default())
    }

    pub fn merge_record(&mut self, record: crate::cloud_progress::VersionedProgress) {
        let versions =
            std::iter::once((record.progress.book_hash.clone(), record.version)).collect();
        self.merge_progress_versioned(&[record.progress], &versions);
    }

    pub fn merge_progress_versioned(
        &mut self,
        remote: &[ProgressEntry],
        versions: &std::collections::BTreeMap<String, crate::cloud_progress::ProgressVersion>,
    ) -> Vec<ProgressEntry> {
        let mut changed = Vec::new();
        for r in remote {
            if let Some(version) = versions.get(&r.book_hash) {
                if !crate::cloud_sync::valid_hash(&r.book_hash)
                    || !crate::cloud_sync::valid_device_id(&version.device)
                    || r.chapter > 100_000
                    || r.block > 10_000_000
                    || r.char_offset > 100_000_000
                    || r.title.len() > 4096
                    || r.chapter_title.as_ref().is_some_and(|t| t.len() > 4096)
                {
                    continue;
                }
            }
            let incoming = versions.get(&r.book_hash).cloned().unwrap_or_else(|| {
                crate::cloud_progress::ProgressVersion {
                    modified_ms: crate::cloud_recent::timestamp_millis(r.timestamp),
                    device: "legacy-lan".into(),
                    legacy: true,
                }
            });
            let current = self.progress_version(&r.book_hash);
            if let Some(local) = self
                .progress
                .iter_mut()
                .find(|p| p.book_hash == r.book_hash)
            {
                // Legacy peers have no author; stabilize equal-time conflicts by locator.
                // Modern forwarded records retain the original clock and author.
                let legacy_tie = incoming.legacy
                    && current.legacy
                    && incoming == current
                    && (r.chapter, r.block, r.char_offset)
                        > (local.chapter, local.block, local.char_offset);
                let title_fill = incoming == current
                    && crate::cloud_progress::same_position(local, r)
                    && local.chapter_title.is_none()
                    && r.chapter_title.is_some();
                if incoming < current || (incoming == current && !legacy_tie && !title_fill) {
                    continue;
                }
                *local = r.clone();
            } else {
                self.progress.push(r.clone());
            }
            self.progress_versions.insert(r.book_hash.clone(), incoming);
            changed.push(r.clone());
        }
        changed
    }

    /// Merge a completed session into the live store; do not replace concurrent local edits.
    pub fn merge_session(&mut self, session: &Self, root: &str) {
        self.merge_progress_versioned(&session.progress, &session.progress_versions);
        for peer in &session.paired {
            if !self.paired.iter().any(|p| p.device_id == peer.device_id) {
                self.paired.push(peer.clone());
            }
        }
        self.save(root);
    }

    /// Commit authenticated pairing changes relative to the connection's
    /// original snapshot. A concurrent unpair or newer pairing wins over a
    /// late network result, even when both operations share a timestamp.
    pub fn merge_session_since(&mut self, session: &Self, baseline: &Self, root: &str) {
        self.merge_progress_versioned(&session.progress, &session.progress_versions);
        self.merge_pairings_since(session, baseline);
        self.save(root);
    }

    pub fn merge_pairings_since(&mut self, session: &Self, baseline: &Self) {
        for peer in &session.paired {
            match (
                self.paired
                    .iter()
                    .position(|p| p.device_id == peer.device_id),
                baseline.find_paired(&peer.device_id),
            ) {
                (None, None) => self.paired.push(peer.clone()),
                (Some(index), Some(original)) if &self.paired[index] == original => {
                    self.paired[index] = peer.clone();
                }
                _ => {}
            }
        }
    }

    /// Reconcile persisted edits, without treating a reopen as a new locator edit.
    pub fn seed_progress(&mut self, root: &str) -> Result<(), String> {
        let library = crate::library::Library::read_snapshot(root)?;
        let mut journal = crate::cloud_sync::SyncJournal::load(root, &self.device_id);
        for entry in &library.books {
            journal.seed_entry(root, entry);
        }
        self.merge_progress_versioned(
            &journal.own.progress.values().cloned().collect::<Vec<_>>(),
            &journal.own.progress_versions,
        );
        Ok(())
    }
}

/// Start a sharing server. Returns the local address string (ip:port).
pub fn start_server(
    bind_addr: &str,
    _data_dir: &str,
    _books_dir: &str,
    _pin: &str,
    _store: Arc<Mutex<PeerStore>>,
) -> Result<(TcpListener, String), String> {
    let listener = TcpListener::bind(bind_addr).map_err(|e| e.to_string())?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    Ok((listener, local_addr))
}

/// Read-only outbound inventory. Incoming books are always written to the
/// session's data directory, never through these paths.
pub struct PeerCatalog {
    root: String,
    by_hash: std::collections::BTreeMap<String, (SharedBookInfo, String, String)>,
}

impl PeerCatalog {
    pub fn snapshot(root: &str) -> Result<Self, String> {
        let mut by_hash = std::collections::BTreeMap::new();
        for entry in crate::library::Library::read_snapshot(root)?.books {
            let Ok(meta) = std::fs::metadata(&entry.path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let hash = crate::library::Library::load_book_config(root, &entry.id)?
                .and_then(|cfg| cfg.file_hash)
                .filter(|hash| crate::cloud_sync::valid_hash(hash))
                .map(Ok)
                .unwrap_or_else(|| crate::file_hash(&entry.path))?;
            by_hash.entry(hash.clone()).or_insert_with(|| {
                (
                    SharedBookInfo {
                        hash,
                        title: entry.title,
                        size: meta.len(),
                    },
                    entry.id,
                    entry.path,
                )
            });
        }
        Ok(Self {
            root: root.to_owned(),
            by_hash,
        })
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.by_hash.contains_key(hash)
    }

    fn read(&self, hash: &str) -> Option<(String, Vec<u8>)> {
        use std::io::Read;
        const LIMIT: u64 = 100 * 1024 * 1024;
        let (info, id, path) = self.by_hash.get(hash)?;
        if info.size > LIMIT {
            return None;
        }
        // A request may arrive long after listing. Recheck membership and open
        // the file under the same lease. Do the actual read outside the lease.
        let file = {
            let _lease = crate::library::access::lock(&self.root).ok()?;
            let live = crate::library::Library::read_snapshot(&self.root).ok()?;
            if !live
                .books
                .iter()
                .any(|book| &book.id == id && &book.path == path)
            {
                return None;
            }
            std::fs::File::open(path).ok()?
        };
        let mut data = Vec::with_capacity(info.size as usize);
        file.take(LIMIT + 1).read_to_end(&mut data).ok()?;
        if data.len() as u64 != info.size || crate::bytes_hash(&data) != hash {
            return None;
        }
        Some((info.title.clone(), data))
    }
}

pub enum PeerBooks<'a> {
    Files(&'a str, &'a [String]),
    Catalog(&'a PeerCatalog),
}

impl PeerBooks<'_> {
    fn list(&self) -> Vec<SharedBookInfo> {
        match self {
            Self::Files(dir, extra) => list_local_books(dir, extra),
            Self::Catalog(index) => index
                .by_hash
                .values()
                .map(|(info, _, _)| info.clone())
                .collect(),
        }
    }

    fn read(&self, hash: &str) -> Option<(String, Vec<u8>)> {
        match self {
            Self::Files(dir, extra) => find_book_by_hash(dir, extra, hash),
            Self::Catalog(index) => index.read(hash),
        }
    }
}

/// Handle a single client connection on the server side.
///
/// Protocol:
///   1. Client → Hello { device_id, device_name, pairing_uuid }
///      2a. If not paired → PairNeeded → PairRequest(pin, pubkey) → PairAccepted/PairRejected
///      2b. If paired → Challenge(nonce, uuid) → ChallengeResponse(sig) → Authenticated
///   3. SessionKey exchange (client encrypts AES key with server's RSA pubkey)
///   4. All subsequent messages are AES-encrypted
pub fn handle_client(
    stream: &mut TcpStream,
    data_dir: &str,
    books_dir: &str,
    pin: &str,
    store: Arc<Mutex<PeerStore>>,
    extra_book_paths: &[String],
) -> Result<(), String> {
    handle_client_with_books(
        stream,
        data_dir,
        pin,
        store,
        PeerBooks::Files(books_dir, extra_book_paths),
    )
}

pub fn handle_client_with_books(
    stream: &mut TcpStream,
    data_dir: &str,
    pin: &str,
    store: Arc<Mutex<PeerStore>>,
    books: PeerBooks<'_>,
) -> Result<(), String> {
    let peer_addr = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or("?".into());
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .ok();
    stream
        .set_write_timeout(Some(std::time::Duration::from_secs(30)))
        .ok();
    dbg_log!("SERVER: new client connection from {}", peer_addr);

    let msg = read_message(stream)?;
    dbg_log!(
        "SERVER: received message: {:?}",
        std::mem::discriminant(&msg)
    );
    let (client_id, client_name, client_uuid) = match &msg {
        Message::Hello {
            device_id,
            device_name,
            pairing_uuid,
        } => (device_id.clone(), device_name.clone(), pairing_uuid.clone()),
        other => {
            dbg_log!(
                "SERVER: expected Hello, got {:?}",
                std::mem::discriminant(other)
            );
            return Err("Expected Hello".into());
        }
    };

    let server_pub_key;
    let server_priv_key;
    let remote_pub_key;
    {
        let s = store
            .lock()
            .map_err(|e| format!("PeerStore lock poisoned: {}", e))?;
        server_pub_key = s.public_key_pem.clone();
        server_priv_key = s.private_key_pem.clone();
        dbg_log!(
            "SERVER: my device_id='{}', has_priv_key={}, has_pub_key={}",
            s.device_id,
            !s.private_key_pem.is_empty(),
            !s.public_key_pem.is_empty()
        );
    }

    // Check if already paired
    let paired_info = store
        .lock()
        .map_err(|e| format!("PeerStore lock poisoned: {}", e))?
        .find_paired(&client_id)
        .cloned();
    dbg_log!(
        "SERVER: paired_info for '{}': {:?}",
        client_id,
        paired_info.as_ref().map(|p| &p.pairing_uuid)
    );

    if let Some(paired) = paired_info {
        if client_uuid.as_deref() != Some(&paired.pairing_uuid) {
            dbg_log!(
                "SERVER: UUID mismatch, re-pairing. client={:?} stored={}",
                client_uuid,
                paired.pairing_uuid
            );
            let (ecdh_secret, ecdh_pub) = crypto::generate_ecdh_keypair();
            write_message(
                stream,
                &Message::PairNeeded {
                    ecdh_public_key: base64_encode(&ecdh_pub),
                },
            )?;
            return handle_pairing(
                stream,
                pin,
                &client_id,
                &client_name,
                &server_pub_key,
                &server_priv_key,
                data_dir,
                &store,
                &ecdh_secret,
            )
            .and_then(|remote_pk| {
                handle_encrypted_session(
                    stream,
                    &server_priv_key,
                    &remote_pk,
                    data_dir,
                    &store,
                    &books,
                )
            });
        }

        dbg_log!("SERVER: re-auth via challenge-response");
        let nonce = crypto::generate_nonce();
        let nonce_b64 = base64_encode(&nonce);
        write_message(
            stream,
            &Message::Challenge {
                nonce: nonce_b64,
                pairing_uuid: paired.pairing_uuid.clone(),
            },
        )?;

        let resp = read_message(stream)?;
        match resp {
            Message::ChallengeResponse { signature } => {
                let sig_bytes = base64_decode(&signature)?;
                let ok = crypto::rsa_verify(&paired.remote_public_key_pem, &nonce, &sig_bytes);
                dbg_log!("SERVER: challenge response verify = {}", ok);
                if !ok {
                    return Err("Challenge verification failed".into());
                }
                write_message(
                    stream,
                    &Message::Authenticated {
                        public_key_pem: Some(server_pub_key.clone()),
                    },
                )?;
                remote_pub_key = paired.remote_public_key_pem.clone();
            }
            _ => return Err("Expected ChallengeResponse".into()),
        }
    } else {
        // ── First-time pairing ──
        dbg_log!("SERVER: first-time pairing for '{}'", client_id);
        let (ecdh_secret, ecdh_pub) = crypto::generate_ecdh_keypair();
        write_message(
            stream,
            &Message::PairNeeded {
                ecdh_public_key: base64_encode(&ecdh_pub),
            },
        )?;
        dbg_log!("SERVER: sent PairNeeded with ECDH pub");
        remote_pub_key = handle_pairing(
            stream,
            pin,
            &client_id,
            &client_name,
            &server_pub_key,
            &server_priv_key,
            data_dir,
            &store,
            &ecdh_secret,
        )?;
        dbg_log!("SERVER: pairing complete");
    }

    dbg_log!("SERVER: starting encrypted session");
    handle_encrypted_session(
        stream,
        &server_priv_key,
        &remote_pub_key,
        data_dir,
        &store,
        &books,
    )
}

/// Handle the pairing sub-protocol on server side. Returns client's public key PEM.
/// Uses ECDH-derived key to encrypt PIN exchange.
#[allow(clippy::too_many_arguments)]
fn handle_pairing(
    stream: &mut TcpStream,
    pin: &str,
    client_id: &str,
    client_name: &str,
    server_pub_key: &str,
    _server_priv_key: &str,
    data_dir: &str,
    store: &Arc<Mutex<PeerStore>>,
    ecdh_secret: &[u8; 32],
) -> Result<String, String> {
    dbg_log!("PAIRING: waiting for PairKeyExchange...");
    // Step 1: Receive client's ECDH public key
    let kex_msg = read_message(stream)?;
    let client_ecdh_pub = match kex_msg {
        Message::PairKeyExchange { ecdh_public_key } => {
            dbg_log!(
                "PAIRING: received PairKeyExchange (len={})",
                ecdh_public_key.len()
            );
            let bytes = base64_decode(&ecdh_public_key)?;
            if bytes.len() != 32 {
                return Err("Invalid ECDH public key length".into());
            }
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            arr
        }
        other => {
            dbg_log!(
                "PAIRING: expected PairKeyExchange, got {:?}",
                std::mem::discriminant(&other)
            );
            return Err("Expected PairKeyExchange".into());
        }
    };

    // Step 2: Derive shared AES key
    let pair_key = crypto::ecdh_derive_key(ecdh_secret, &client_ecdh_pub)?;
    dbg_log!(
        "PAIRING: derived ECDH key, first 4 bytes: {:02x}{:02x}{:02x}{:02x}",
        pair_key[0],
        pair_key[1],
        pair_key[2],
        pair_key[3]
    );
    let mut pair_recv_ctr: u64 = 0;
    let mut pair_send_ctr: u64 = 1;

    // Step 3: Encrypted PIN exchange
    const MAX_ATTEMPTS: u32 = 5;
    let mut attempts = 0u32;
    loop {
        dbg_log!(
            "PAIRING: reading encrypted PairRequest (attempt {})...",
            attempts + 1
        );
        let pair_msg = crypto::read_encrypted_message(stream, &pair_key, &mut pair_recv_ctr)?;
        match pair_msg {
            Message::PairRequest {
                pin: client_pin,
                public_key_pem,
            } => {
                if client_pin == pin {
                    let pairing_uuid = Uuid::new_v4().to_string();
                    let (device_id, device_name) = {
                        let s = store
                            .lock()
                            .map_err(|e| format!("PeerStore lock poisoned: {}", e))?;
                        (s.device_id.clone(), s.device_name.clone())
                    };
                    crypto::write_encrypted_message(
                        stream,
                        &Message::PairAccepted {
                            pairing_uuid: pairing_uuid.clone(),
                            public_key_pem: server_pub_key.to_string(),
                            device_name,
                            device_id: Some(device_id),
                        },
                        &pair_key,
                        &mut pair_send_ctr,
                    )?;
                    dbg_log!("PAIRING: sent PairAccepted, saving pairing info...");
                    // Save pairing
                    let mut s = store
                        .lock()
                        .map_err(|e| format!("PeerStore lock poisoned: {}", e))?;
                    s.add_paired(
                        client_id.to_string(),
                        client_name.to_string(),
                        pairing_uuid,
                        public_key_pem.clone(),
                    );
                    s.save(data_dir);
                    dbg_log!("PAIRING: pairing saved successfully");
                    return Ok(public_key_pem);
                } else {
                    attempts += 1;
                    dbg_log!(
                        "PAIRING: PIN mismatch! attempt {}/{}",
                        attempts,
                        MAX_ATTEMPTS
                    );
                    crypto::write_encrypted_message(
                        stream,
                        &Message::PairRejected,
                        &pair_key,
                        &mut pair_send_ctr,
                    )?;
                    if attempts >= MAX_ATTEMPTS {
                        dbg_log!("PAIRING: max attempts reached, rejecting");
                        return Err("Too many failed PIN attempts".into());
                    }
                }
            }
            _ => return Err("Expected PairRequest".into()),
        }
    }
}

/// After authentication, exchange AES session key and handle encrypted data commands.
fn handle_encrypted_session(
    stream: &mut TcpStream,
    server_priv_key: &str,
    _remote_pub_key: &str,
    data_dir: &str,
    store: &Arc<Mutex<PeerStore>>,
    books: &PeerBooks<'_>,
) -> Result<(), String> {
    dbg_log!("SESSION: waiting for SessionKey...");
    // Receive AES session key (encrypted with our RSA public key)
    let sk_msg = read_message(stream)?;
    let aes_key: [u8; 32] = match sk_msg {
        Message::SessionKey { encrypted_key } => {
            dbg_log!(
                "SESSION: received SessionKey (encrypted len={})",
                encrypted_key.len()
            );
            let encrypted = base64_decode(&encrypted_key)?;
            let key_bytes = match crypto::rsa_decrypt(server_priv_key, &encrypted) {
                Ok(k) => k,
                Err(e) => {
                    let _ = write_message(
                        stream,
                        &Message::Error {
                            message: format!("Session key decrypt failed; re-pair required: {e}"),
                        },
                    );
                    return Err(format!("Session key decrypt failed: {e}"));
                }
            };
            if key_bytes.len() != 32 {
                let _ = write_message(
                    stream,
                    &Message::Error {
                        message: "Invalid session key length; re-pair required".into(),
                    },
                );
                return Err("Invalid session key length".into());
            }
            let mut k = [0u8; 32];
            k.copy_from_slice(&key_bytes);
            k
        }
        other => {
            dbg_log!(
                "SESSION: expected SessionKey, got {:?}",
                std::mem::discriminant(&other)
            );
            return Err("Expected SessionKey".into());
        }
    };
    dbg_log!("SESSION: AES key decrypted OK, sending Ack");
    write_message(stream, &Message::SessionKeyAck)?;

    // Counters: server uses even for encrypt (send), odd for decrypt (recv)
    // Client uses odd for encrypt (send), even for decrypt (recv)
    let mut send_counter: u64 = 0; // server sends: 0, 2, 4, ...
    let mut recv_counter: u64 = 1; // server receives: 1, 3, 5, ...

    // Encrypted command loop
    loop {
        dbg_log!("SESSION: waiting for next command...");
        let cmd = match crypto::read_encrypted_message(stream, &aes_key, &mut recv_counter) {
            Ok(m) => m,
            Err(e) => {
                // If the read fails with an EOF-like error it usually means the
                // remote side closed the connection (older client without Goodbye).
                // Log at debug level only – this is not a real error.
                dbg_log!("SESSION: peer disconnected ({})", e);
                break;
            }
        };
        match cmd {
            Message::ListBooks => {
                let books = books.list();
                dbg_log!("SESSION: ListBooks -> returning {} books", books.len());
                crypto::write_encrypted_message(
                    stream,
                    &Message::BookList { books },
                    &aes_key,
                    &mut send_counter,
                )?;
            }
            Message::RequestBook { hash } => match books.read(&hash) {
                Some((title, data)) => {
                    crypto::write_encrypted_message(
                        stream,
                        &Message::BookData {
                            title,
                            hash: hash.clone(),
                            size: data.len() as u64,
                        },
                        &aes_key,
                        &mut send_counter,
                    )?;
                    crypto::write_encrypted_raw(stream, &aes_key, &mut send_counter, &data)?;
                }
                None => {
                    crypto::write_encrypted_message(
                        stream,
                        &Message::BookNotFound { hash },
                        &aes_key,
                        &mut send_counter,
                    )?;
                }
            },
            Message::SendBook { title, hash, size } => {
                let data = crypto::read_encrypted_raw_limited(
                    stream,
                    &aes_key,
                    &mut recv_counter,
                    100 * 1024 * 1024,
                )?;
                let entry = {
                    let _access = crate::library::access::lock(data_dir)?;
                    validate_received_book(data_dir, &data, &hash, size)?;
                    let mut library = crate::library::Library::load_from(data_dir)?;
                    library.add_or_update_from_bytes(data_dir, title, &data, 0, None)?
                };
                if std::path::Path::new(&entry.path).exists() {
                    crypto::write_encrypted_message(
                        stream,
                        &Message::BookReceived { hash },
                        &aes_key,
                        &mut send_counter,
                    )?;
                } else {
                    dbg_log!("SESSION: failed to persist received book, not sending ACK");
                    return Err("Failed to persist received book".into());
                }
            }
            // A download acknowledgement completes one book, not the session.
            // The client may request more missing books before sending Goodbye.
            Message::BookReceived { .. } => {}
            Message::SyncProgress {
                entries,
                activity,
                versions,
            } => {
                let device = store.lock().map_err(|e| e.to_string())?.device_id.clone();
                crate::reading_activity::import(data_dir, &device, &activity)?;
                let mut seeded = store.lock().map_err(|e| e.to_string())?.clone();
                seeded.seed_progress(data_dir)?;
                let (all_progress, all_versions) = {
                    let mut s = store
                        .lock()
                        .map_err(|e| format!("PeerStore lock poisoned: {}", e))?;
                    s.merge_progress_versioned(&seeded.progress, &seeded.progress_versions);
                    s.merge_progress_versioned(&entries, &versions);
                    s.save(data_dir);
                    (s.progress.clone(), s.progress_versions.clone())
                };
                crypto::write_encrypted_message(
                    stream,
                    &Message::ProgressResponse {
                        entries: all_progress,
                        versions: all_versions,
                        activity: crate::reading_activity::snapshots(data_dir, &device)?,
                    },
                    &aes_key,
                    &mut send_counter,
                )?;
            }
            Message::Goodbye => {
                dbg_log!("SESSION: received Goodbye, closing session");
                break;
            }
            _ => break,
        }
    }
    Ok(())
}

/// Connect to a peer, authenticate, and establish encrypted session.
/// Returns (TcpStream, aes_key, send_counter, recv_counter).
pub fn connect_to_peer(
    addr: &str,
    store: &mut PeerStore,
    data_dir: &str,
    remote_device_id: Option<&str>,
    pin: Option<&str>,
) -> Result<(TcpStream, [u8; 32], u64, u64), String> {
    let stream = TcpStream::connect(addr).map_err(|e| {
        dbg_log!("CONNECT: TCP connect failed: {}", e);
        format!("连接失败: {e}")
    })?;
    connect_with_stream(stream, store, data_dir, remote_device_id, pin)
}
/// Use an already-connected stream so mobile adapters can interrupt a handshake.
pub fn connect_with_stream(
    mut stream: TcpStream,
    store: &mut PeerStore,
    data_dir: &str,
    remote_device_id: Option<&str>,
    pin: Option<&str>,
) -> Result<(TcpStream, [u8; 32], u64, u64), String> {
    dbg_log!("CONNECT: TCP connected OK");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .ok();

    // Look up if we're already paired with this device
    let pairing_uuid = remote_device_id
        .and_then(|id| store.find_paired(id))
        .map(|p| p.pairing_uuid.clone());

    write_message(
        &mut stream,
        &Message::Hello {
            device_id: store.device_id.clone(),
            device_name: store.device_name.clone(),
            pairing_uuid: pairing_uuid.clone(),
        },
    )?;
    dbg_log!("CONNECT: Hello sent, device_id={}", store.device_id);

    let remote_pub_key;
    let resp = read_message(&mut stream)?;
    match resp {
        Message::PairNeeded { ecdh_public_key } => {
            dbg_log!(
                "CONNECT: got PairNeeded, ECDH pub len={}",
                ecdh_public_key.len()
            );
            // Need to pair — requires PIN
            let pin = pin.ok_or("需要配对 PIN")?;

            // Step 1: ECDH key exchange
            let server_ecdh_bytes = base64_decode(&ecdh_public_key)?;
            if server_ecdh_bytes.len() != 32 {
                return Err("Invalid server ECDH key".into());
            }
            let mut server_ecdh_pub = [0u8; 32];
            server_ecdh_pub.copy_from_slice(&server_ecdh_bytes);

            let (client_ecdh_secret, client_ecdh_pub) = crypto::generate_ecdh_keypair();
            write_message(
                &mut stream,
                &Message::PairKeyExchange {
                    ecdh_public_key: base64_encode(&client_ecdh_pub),
                },
            )?;
            dbg_log!("CONNECT: sent PairKeyExchange");

            let pair_key = crypto::ecdh_derive_key(&client_ecdh_secret, &server_ecdh_pub)?;
            dbg_log!(
                "CONNECT: derived ECDH key, first 4 bytes: {:02x}{:02x}{:02x}{:02x}",
                pair_key[0],
                pair_key[1],
                pair_key[2],
                pair_key[3]
            );
            let mut pair_send_ctr: u64 = 0;
            let mut pair_recv_ctr: u64 = 1;

            // Step 2: Send PIN + RSA public key (encrypted with ECDH-derived key)
            let my_pub_key = store.public_key_pem.clone();
            crypto::write_encrypted_message(
                &mut stream,
                &Message::PairRequest {
                    pin: pin.to_string(),
                    public_key_pem: my_pub_key,
                },
                &pair_key,
                &mut pair_send_ctr,
            )?;
            dbg_log!("CONNECT: waiting for pair response...");
            let pair_resp =
                crypto::read_encrypted_message(&mut stream, &pair_key, &mut pair_recv_ctr)?;
            match pair_resp {
                Message::PairAccepted {
                    pairing_uuid,
                    public_key_pem,
                    device_name,
                    device_id,
                } => {
                    let remote_id = device_id
                        .or_else(|| remote_device_id.map(str::to_string))
                        .unwrap_or_else(|| "unknown".to_string());
                    store.add_paired(remote_id, device_name, pairing_uuid, public_key_pem.clone());
                    store.save(data_dir);
                    remote_pub_key = public_key_pem;
                }
                Message::PairRejected => {
                    dbg_log!("CONNECT: PairRejected! PIN was wrong");
                    return Err("PIN 不正确".into());
                }
                other => {
                    dbg_log!(
                        "CONNECT: unexpected pair response: {:?}",
                        std::mem::discriminant(&other)
                    );
                    return Err("意外响应".into());
                }
            }
        }
        Message::Challenge {
            nonce,
            pairing_uuid: server_uuid,
        } => {
            // Already paired — verify UUID and respond to challenge
            if pairing_uuid.as_deref() != Some(&server_uuid) {
                dbg_log!("CONNECT: UUID mismatch!");
                return Err("配对 UUID 不匹配".into());
            }
            let nonce_bytes = base64_decode(&nonce)?;
            let sig = crypto::rsa_sign(&store.private_key_pem, &nonce_bytes)?;
            write_message(
                &mut stream,
                &Message::ChallengeResponse {
                    signature: base64_encode(&sig),
                },
            )?;
            dbg_log!("CONNECT: sent ChallengeResponse, waiting for auth...");
            let auth_resp = read_message(&mut stream)?;
            match auth_resp {
                Message::Authenticated { public_key_pem } => {
                    dbg_log!(
                        "CONNECT: Authenticated! server_pub_from_auth={} ",
                        public_key_pem.as_ref().map(|_| "yes").unwrap_or("no")
                    );

                    if let Some(current_server_pub) = public_key_pem.filter(|s| !s.is_empty()) {
                        remote_pub_key = current_server_pub.clone();
                        if let Some(id) = remote_device_id {
                            if let Some(existing) = store.find_paired(id).cloned() {
                                store.add_paired(
                                    existing.device_id,
                                    existing.device_name,
                                    existing.pairing_uuid,
                                    current_server_pub,
                                );
                                store.save(data_dir);
                            }
                        }
                    } else {
                        remote_pub_key = remote_device_id
                            .and_then(|id| store.find_paired(id))
                            .map(|p| p.remote_public_key_pem.clone())
                            .ok_or("No stored public key for peer")?;
                    }
                }
                other => {
                    dbg_log!(
                        "CONNECT: auth failed, got {:?}",
                        std::mem::discriminant(&other)
                    );
                    return Err("认证失败".into());
                }
            }
        }
        other => {
            dbg_log!(
                "CONNECT: unexpected response: {:?}",
                std::mem::discriminant(&other)
            );
            return Err("意外响应".into());
        }
    }

    // ── Session key exchange ──
    dbg_log!("CONNECT: generating AES session key...");
    let aes_key = crypto::generate_aes_key();
    let encrypted_key = crypto::rsa_encrypt(&remote_pub_key, &aes_key)?;
    write_message(
        &mut stream,
        &Message::SessionKey {
            encrypted_key: base64_encode(&encrypted_key),
        },
    )?;
    dbg_log!("CONNECT: SessionKey sent, waiting for Ack...");
    let ack = read_message(&mut stream)?;
    match ack {
        Message::SessionKeyAck => {
            dbg_log!("CONNECT: SessionKeyAck received, session established!");
        }
        Message::Error { message } => {
            dbg_log!("CONNECT: SessionKey error from server: {}", message);
            return Err(message);
        }
        other => {
            dbg_log!(
                "CONNECT: expected SessionKeyAck, got {:?}",
                std::mem::discriminant(&other)
            );
            return Err("Expected SessionKeyAck".into());
        }
    }

    // Client counters: odd for send (1,3,5,...), even for recv (0,2,4,...)
    let send_counter: u64 = 1;
    let recv_counter: u64 = 0;

    Ok((stream, aes_key, send_counter, recv_counter))
}

#[allow(clippy::too_many_arguments)]
pub fn auto_sync_session(
    stream: &mut TcpStream,
    aes_key: &[u8; 32],
    send_ctr: &mut u64,
    recv_ctr: &mut u64,
    store: &mut PeerStore,
    data_dir: &str,
    books_dir: &str,
    extra_book_paths: &[String],
) -> Result<(Vec<ProgressEntry>, Vec<SharedBookInfo>), String> {
    auto_sync_session_with_books(
        stream,
        aes_key,
        send_ctr,
        recv_ctr,
        store,
        data_dir,
        PeerBooks::Files(books_dir, extra_book_paths),
    )
}

pub fn auto_sync_session_with_books(
    stream: &mut TcpStream,
    aes_key: &[u8; 32],
    send_ctr: &mut u64,
    recv_ctr: &mut u64,
    store: &mut PeerStore,
    data_dir: &str,
    books: PeerBooks<'_>,
) -> Result<(Vec<ProgressEntry>, Vec<SharedBookInfo>), String> {
    dbg_log!(
        "SYNC: starting auto_sync, progress entries={}",
        store.progress.len()
    );
    store.seed_progress(data_dir)?;
    crypto::write_encrypted_message(
        stream,
        &Message::SyncProgress {
            entries: store.progress.clone(),
            versions: store.progress_versions.clone(),
            activity: crate::reading_activity::snapshots(data_dir, &store.device_id)?,
        },
        aes_key,
        send_ctr,
    )?;
    dbg_log!("SYNC: SyncProgress sent, waiting for ProgressResponse...");

    let changed_progress = match crypto::read_encrypted_message(stream, aes_key, recv_ctr)? {
        Message::ProgressResponse {
            entries,
            activity,
            versions,
        } => {
            crate::reading_activity::import(data_dir, &store.device_id, &activity)?;
            dbg_log!("SYNC: got ProgressResponse with {} entries", entries.len());
            let changed = store.merge_progress_versioned(&entries, &versions);
            store.save(data_dir);
            dbg_log!("SYNC: progress merged, {} changed", changed.len());
            changed
        }
        other => {
            dbg_log!(
                "SYNC: expected ProgressResponse, got {:?}",
                std::mem::discriminant(&other)
            );
            return Err("Expected ProgressResponse".into());
        }
    };

    dbg_log!("SYNC: requesting book list...");
    crypto::write_encrypted_message(stream, &Message::ListBooks, aes_key, send_ctr)?;
    match crypto::read_encrypted_message(stream, aes_key, recv_ctr)? {
        Message::BookList {
            books: remote_books,
        } => {
            dbg_log!("SYNC: remote has {} books", remote_books.len());
            let mut local_books: std::collections::HashSet<_> =
                books.list().into_iter().map(|b| b.hash).collect();
            dbg_log!("SYNC: local has {} books", local_books.len());
            for rb in &remote_books {
                if local_books.insert(rb.hash.clone()) {
                    dbg_log!(
                        "SYNC: downloading missing book: {} (hash={})",
                        rb.title,
                        rb.hash
                    );
                    crypto::write_encrypted_message(
                        stream,
                        &Message::RequestBook {
                            hash: rb.hash.clone(),
                        },
                        aes_key,
                        send_ctr,
                    )?;
                    match crypto::read_encrypted_message(stream, aes_key, recv_ctr)? {
                        Message::BookData { title, hash, size } => {
                            let data = crypto::read_encrypted_raw_limited(
                                stream,
                                aes_key,
                                recv_ctr,
                                100 * 1024 * 1024,
                            )?;
                            if hash != rb.hash {
                                return Err("Downloaded book hash mismatch".into());
                            }
                            {
                                let _access = crate::library::access::lock(data_dir)?;
                                validate_received_book(data_dir, &data, &hash, size)?;
                                let mut library = crate::library::Library::load_from(data_dir)?;
                                let _ = library
                                    .add_or_update_from_bytes(data_dir, title, &data, 0, None)?;
                            }
                            crypto::write_encrypted_message(
                                stream,
                                &Message::BookReceived {
                                    hash: rb.hash.clone(),
                                },
                                aes_key,
                                send_ctr,
                            )?;
                        }
                        Message::BookNotFound { .. } => {}
                        _ => return Err("Expected BookData or BookNotFound".into()),
                    }
                }
            }
            // Signal the server we're done so it doesn't see an unexpected EOF.
            let _ = crypto::write_encrypted_message(stream, &Message::Goodbye, aes_key, send_ctr);
            Ok((changed_progress, remote_books))
        }
        _ => Err("Expected BookList".into()),
    }
}

fn list_local_books(books_dir: &str, extra_paths: &[String]) -> Vec<SharedBookInfo> {
    let mut books = Vec::new();
    let mut seen_hashes = std::collections::HashSet::new();
    let dir = PathBuf::from(books_dir);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("epub") {
                if let Ok(meta) = std::fs::metadata(&path) {
                    let hash = match crate::epub::EpubBook::file_hash(&path.to_string_lossy()) {
                        Ok(h) if !h.is_empty() => h,
                        _ => {
                            dbg_log!("list_local_books: skipping {:?}, hash failed", path);
                            continue;
                        }
                    };
                    if seen_hashes.insert(hash.clone()) {
                        let title = crate::epub::EpubBook::read_title(&path).unwrap_or_else(|| {
                            path.file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string()
                        });
                        books.push(SharedBookInfo {
                            title,
                            hash,
                            size: meta.len(),
                        });
                    }
                }
            }
        }
    }
    // Also include books from extra paths (e.g. Library entries)
    for extra in extra_paths {
        let p = PathBuf::from(extra);
        if p.extension().and_then(|e| e.to_str()) == Some("epub") {
            if let Ok(meta) = std::fs::metadata(&p) {
                let hash = match crate::epub::EpubBook::file_hash(extra) {
                    Ok(h) if !h.is_empty() => h,
                    _ => continue,
                };
                if seen_hashes.insert(hash.clone()) {
                    let title = crate::epub::EpubBook::read_title(&p).unwrap_or_else(|| {
                        p.file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    });
                    books.push(SharedBookInfo {
                        title,
                        hash,
                        size: meta.len(),
                    });
                }
            }
        }
    }
    books
}

fn find_book_by_hash(
    books_dir: &str,
    extra_paths: &[String],
    target_hash: &str,
) -> Option<(String, Vec<u8>)> {
    let dir = PathBuf::from(books_dir);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("epub") {
                if let Ok(hash) = crate::epub::EpubBook::file_hash(&path.to_string_lossy()) {
                    if hash == target_hash {
                        let title = crate::epub::EpubBook::read_title(&path).unwrap_or_else(|| {
                            path.file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string()
                        });
                        if let Ok(data) = std::fs::read(&path) {
                            return Some((title, data));
                        }
                    }
                }
            }
        }
    }
    // Also check extra paths
    for extra in extra_paths {
        let p = PathBuf::from(extra);
        if p.extension().and_then(|e| e.to_str()) == Some("epub") {
            if let Ok(hash) = crate::epub::EpubBook::file_hash(extra) {
                if hash == target_hash {
                    let title = crate::epub::EpubBook::read_title(&p).unwrap_or_else(|| {
                        p.file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    });
                    if let Ok(data) = std::fs::read(&p) {
                        return Some((title, data));
                    }
                }
            }
        }
    }
    None
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Unknown".into())
}

fn validate_received_book(
    data_dir: &str,
    data: &[u8],
    hash: &str,
    size: u64,
) -> Result<(), String> {
    if data.len() as u64 != size
        || data.len() > 100 * 1024 * 1024
        || crate::bytes_hash(data) != hash
    {
        return Err("Received EPUB hash or size mismatch".into());
    }
    let path = PathBuf::from(data_dir).join(format!(".incoming-{}.epub", Uuid::new_v4()));
    std::fs::create_dir_all(data_dir).map_err(|_| "Cannot save received EPUB")?;
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let scratch = Scratch(path);
    std::fs::write(&scratch.0, data).map_err(|_| "Cannot save received EPUB")?;
    let book = crate::epub::EpubBook::open_lazy(&scratch.0)?;
    if book.chapters.is_empty() {
        return Err("EPUB has no readable chapters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn session_commits_repair_without_overwriting_concurrent_pairing_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut baseline = PeerStore::default();
        baseline.add_paired(
            "peer".into(),
            "Reader".into(),
            "old".into(),
            "old-key".into(),
        );
        let mut session = baseline.clone();
        session.add_paired(
            "peer".into(),
            "Reader".into(),
            "new".into(),
            "new-key".into(),
        );
        let mut live = baseline.clone();
        live.merge_session_since(&session, &baseline, root);
        assert_eq!(live.find_paired("peer").unwrap().pairing_uuid, "new");
        let saved: PeerStore =
            serde_json::from_slice(&std::fs::read(dir.path().join("peers.json")).unwrap()).unwrap();
        assert_eq!(
            saved.find_paired("peer").unwrap().remote_public_key_pem,
            "new-key"
        );

        let mut removed = baseline.clone();
        removed.remove_paired("peer");
        removed.merge_session_since(&session, &baseline, root);
        assert!(!removed.is_paired("peer"));

        let mut concurrent = baseline.clone();
        concurrent.add_paired(
            "peer".into(),
            "Reader".into(),
            "concurrent".into(),
            "other-key".into(),
        );
        concurrent.merge_session_since(&session, &baseline, root);
        assert_eq!(
            concurrent.find_paired("peer").unwrap().pairing_uuid,
            "concurrent"
        );

        session.add_paired(
            "second".into(),
            "Other".into(),
            "fresh".into(),
            "key".into(),
        );
        live.merge_session_since(&session, &baseline, root);
        assert!(live.is_paired("second"));
    }

    struct Pairing {
        _dir: tempfile::TempDir,
        server_root: String,
        client_root: String,
        server_id: String,
        server: Arc<Mutex<PeerStore>>,
        client: PeerStore,
    }
    impl Pairing {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let server_root = dir.path().join("server");
            let client_root = dir.path().join("client");
            std::fs::create_dir(&server_root).unwrap();
            std::fs::create_dir(&client_root).unwrap();
            let server_root = server_root.to_string_lossy().into_owned();
            let client_root = client_root.to_string_lossy().into_owned();
            let server = PeerStore::load(&server_root);
            let client = PeerStore::load(&client_root);
            Self {
                _dir: dir,
                server_root,
                client_root,
                server_id: server.device_id.clone(),
                server: Arc::new(Mutex::new(server)),
                client,
            }
        }
        fn connect(&mut self, known: bool, pin: Option<&str>) -> Result<(), String> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            let store = self.server.clone();
            let root = self.server_root.clone();
            let worker = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                    .unwrap();
                // Pairing is followed by optional sync. The test client closes after auth.
                let _ = handle_client(&mut stream, &root, &root, "1234", store, &[]);
            });
            // Drop the open socket before joining the worker waiting for a sync request.
            let result = connect_to_peer(
                &addr,
                &mut self.client,
                &self.client_root,
                known.then_some(self.server_id.as_str()),
                pin,
            )
            .map(drop);
            worker.join().unwrap();
            result
        }
    }

    #[test]
    fn pairing_persists_both_identities_and_reconnects_without_a_pin() {
        let mut pair = Pairing::new();
        pair.connect(true, Some("1234")).unwrap();
        assert!(pair.client.is_paired(&pair.server_id));
        assert!(pair
            .server
            .lock()
            .unwrap()
            .is_paired(&pair.client.device_id));
        pair.connect(true, None).unwrap();
    }

    #[test]
    fn test_pairing_wrong_pin() {
        let mut pair = Pairing::new();
        assert!(pair
            .connect(true, Some("5678"))
            .unwrap_err()
            .contains("PIN"));
        assert!(pair.client.paired.is_empty());
        assert!(pair.server.lock().unwrap().paired.is_empty());
    }

    #[test]
    fn test_manual_pairing_without_remote_id_should_store_real_server_id() {
        let mut pair = Pairing::new();
        pair.connect(false, Some("1234")).unwrap();
        assert!(pair.client.is_paired(&pair.server_id));
        assert!(!pair.client.is_paired("unknown"));
        pair.connect(true, None).unwrap();
    }

    #[test]
    fn outbound_catalog_never_serves_replaced_or_removed_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = crate::library::Library::load_from(root).unwrap();
        let entry = library
            .add_or_update_from_bytes(root, "Book".into(), b"first", 0, None)
            .unwrap();
        let catalog = PeerCatalog::snapshot(root).unwrap();
        let hash = crate::bytes_hash(b"first");
        assert_eq!(catalog.read(&hash).unwrap().1, b"first");
        std::fs::write(&entry.path, b"other").unwrap();
        assert!(catalog.read(&hash).is_none());
        std::fs::write(&entry.path, b"first").unwrap();
        library.hide_by_path(root, &entry.path).unwrap();
        assert!(catalog.read(&hash).is_none());
    }

    #[test]
    fn test_list_local_books_includes_extra_paths() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path();
        let books_dir = tmp.join("books");
        let _ = std::fs::create_dir_all(&books_dir);

        let external = tmp.join("external.epub");
        let _ = std::fs::write(&external, b"not-a-real-epub-but-hashable");

        let books_dir_str = books_dir.to_string_lossy().to_string();
        let external_str = external.to_string_lossy().to_string();
        let books = list_local_books(&books_dir_str, std::slice::from_ref(&external_str));

        assert_eq!(books.len(), 1);
        assert_eq!(
            books[0].hash,
            crate::epub::EpubBook::file_hash(&external_str).unwrap()
        );
    }

    #[test]
    fn test_merge_progress_should_fill_missing_chapter_title_on_equal_timestamp() {
        let mut store = PeerStore::default();
        store.progress.push(ProgressEntry {
            book_hash: "h1".into(),
            title: "Book".into(),
            chapter: 17,
            block: 0,
            char_offset: 0,
            chapter_title: None,
            timestamp: 100,
        });

        let changed = store.merge_progress(&[ProgressEntry {
            book_hash: "h1".into(),
            title: "Book".into(),
            chapter: 17,
            block: 0,
            char_offset: 0,
            chapter_title: Some("第16章 被妹妹讨厌了".into()),
            timestamp: 100,
        }]);

        assert_eq!(changed.len(), 1);
        assert_eq!(store.progress.len(), 1);
        assert_eq!(
            store.progress[0].chapter_title.as_deref(),
            Some("第16章 被妹妹讨厌了")
        );
    }

    #[test]
    fn test_merge_progress_should_update_block_in_same_chapter() {
        let mut store = PeerStore::default();
        store.progress.push(ProgressEntry {
            book_hash: "h1".into(),
            title: "Book".into(),
            chapter: 17,
            block: 3,
            char_offset: 0,
            chapter_title: None,
            timestamp: 100,
        });

        let changed = store.merge_progress(&[ProgressEntry {
            book_hash: "h1".into(),
            title: "Book".into(),
            chapter: 17,
            block: 12,
            char_offset: 4,
            chapter_title: None,
            timestamp: 100,
        }]);

        assert_eq!(changed.len(), 1);
        assert_eq!(store.progress[0].block, 12);
        assert_eq!(store.progress[0].char_offset, 4);
    }

    #[test]
    fn test_reauth_with_stale_server_pubkey_should_self_heal() {
        let mut pair = Pairing::new();
        pair.connect(true, Some("1234")).unwrap();
        let original = pair
            .client
            .find_paired(&pair.server_id)
            .unwrap()
            .remote_public_key_pem
            .clone();
        let (_, wrong_pub) = crypto::generate_rsa_keypair().unwrap();
        pair.client
            .paired
            .iter_mut()
            .find(|p| p.device_id == pair.server_id)
            .unwrap()
            .remote_public_key_pem = wrong_pub;
        pair.client.save(&pair.client_root);
        pair.connect(true, None).unwrap();
        assert_eq!(
            pair.client
                .find_paired(&pair.server_id)
                .unwrap()
                .remote_public_key_pem,
            original
        );
    }
}
