//! GitHub sync stages and commits on the worker. The window owns the live journal.
use crate::{
    app::ReaderApp,
    github_sync::{
        self,
        mobile::{self, CommittedSync, SyncRequest},
        SyncPhase, TransferFailure,
    },
};
use eframe::egui;
use reader_core::{library::Library, sharing::ProgressEntry};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

type Journal = reader_core::cloud_sync::SyncJournal;
#[derive(Default)]
pub struct CloudSyncState {
    journal: Option<Journal>,
    pending: Option<mpsc::Receiver<Result<CommittedSync, String>>>,
    cancel: Arc<AtomicBool>,
    last_attempt: Option<Instant>,
    dirty_at: Option<Instant>,
    retry_delay: u64,
    throttled: bool,
    phase: Option<SyncPhase>,
    retry_failed: bool,
    failed: Vec<TransferFailure>,
    pub needs_auth: bool,
    pub status: String,
    pub completed_at: Option<u64>,
    account: Option<String>,
}
impl CloudSyncState {
    pub fn is_syncing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn clear_account(&mut self) {
        self.stop();
        self.completed_at = None;
        self.status.clear();
        self.retry_delay = 300;
        self.failed.clear();
    }
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        // Drain the previous worker before reusing its staging directory.
        // A commit already in progress must finish even if the account changes.
        self.last_attempt = None;
        self.account = None;
        self.phase = None;
    }
}
impl Drop for CloudSyncState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}
impl ReaderApp {
    pub fn cloud_set_enabled(&mut self, enabled: bool) {
        self.github_sync_enabled = enabled;
        if enabled {
            self.cloud_sync.needs_auth = self.github_token.is_none();
            self.cloud_sync.last_attempt = None;
            self.cloud_sync.account = self.github_username.clone();
        } else {
            self.cloud_sync.stop();
        }
    }

    pub fn github_prepare_sync(&mut self) {
        if self.github_token.is_some() && self.github_repo_authorized && !self.cloud_sync.needs_auth
        {
            self.cloud_set_enabled(true);
            self.cloud_start_sync();
        } else {
            self.github_start_sync_device_flow();
        }
    }
    pub(crate) fn cloud_invalidate_journal(&mut self) {
        self.cloud_sync.journal = None;
    }
    pub(crate) fn cloud_journal_init(&mut self) {
        if self.cloud_sync.journal.is_some() {
            return;
        }
        let device_id = self
            .peer_store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .device_id
            .clone();
        let mut journal = Journal::load(&self.data_dir, &device_id);
        for entry in &self.library.books {
            journal.seed_entry(&self.data_dir, entry);
        }
        self.cloud_sync.journal = Some(journal);
    }
    fn cloud_save_journal(&mut self) {
        if let Some(journal) = &mut self.cloud_sync.journal {
            let result = journal.save(&self.data_dir);
            if result.is_err() {
                self.cloud_sync.status = self.i18n.t("cloud.save_failed").into();
            }
        }
    }
    pub(crate) fn cloud_record_recent(&mut self) {
        self.cloud_journal_init();
        if let Some(journal) = &mut self.cloud_sync.journal {
            journal.capture_recent(&self.data_dir);
        }
        self.cloud_sync.dirty_at = Some(Instant::now());
        self.cloud_save_journal();
    }
    pub(crate) fn cloud_stored_progress(
        &mut self,
        hash: &str,
    ) -> Option<reader_core::cloud_progress::VersionedProgress> {
        self.cloud_journal_init();
        self.cloud_sync
            .journal
            .as_ref()?
            .own
            .versioned_progress(hash)
    }
    pub(crate) fn cloud_accept_progress(
        &mut self,
        record: &reader_core::cloud_progress::VersionedProgress,
    ) -> bool {
        self.cloud_journal_init();
        let journal = self.cloud_sync.journal.as_mut().unwrap();
        if journal
            .own
            .progress
            .contains_key(&record.progress.book_hash)
            && journal.own.progress_version(&record.progress.book_hash) > record.version
        {
            return false;
        }
        if journal
            .own
            .progress
            .get(&record.progress.book_hash)
            .is_some_and(|p| {
                reader_core::cloud_progress::same_position(p, &record.progress)
                    && p.chapter_title == record.progress.chapter_title
                    && journal.own.progress_version(&record.progress.book_hash) == record.version
            })
        {
            return true;
        }
        journal.accept(record);
        self.cloud_sync.dirty_at = Some(Instant::now());
        self.cloud_save_journal();
        true
    }
    pub(crate) fn cloud_record_progress(
        &mut self,
        p: ProgressEntry,
        event_ms: u64,
    ) -> Option<reader_core::cloud_progress::VersionedProgress> {
        self.cloud_journal_init();
        let journal = self.cloud_sync.journal.as_mut().unwrap();
        let hash = p.book_hash.clone();
        if !journal.record_at(p, event_ms) {
            return None;
        }
        let record = journal.own.versioned_progress(&hash)?;
        self.cloud_sync.dirty_at = Some(Instant::now());
        self.cloud_save_journal();
        Some(record)
    }
    pub fn cloud_start_sync(&mut self) {
        if self.book_share.receive && self.book_share.busy {
            return;
        }
        self.cloud_start_phase(SyncPhase::Progress, false);
    }
    fn cloud_start_phase(&mut self, phase: SyncPhase, retry_failed: bool) {
        if self.backup.busy()
            || !self.github_sync_enabled
            || self.cloud_sync.pending.is_some()
            || (phase == SyncPhase::Progress
                && self.cloud_sync.throttled
                && self.cloud_sync.last_attempt.is_some_and(|time| {
                    time.elapsed() < Duration::from_secs(self.cloud_sync.retry_delay)
                }))
        {
            return;
        }
        let (Some(token), Some(owner)) = (self.github_token.clone(), self.github_username.clone())
        else {
            self.cloud_sync.needs_auth = true;
            return;
        };
        self.record_outgoing_progress();
        let device = self
            .peer_store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .device_id
            .clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cloud_sync.cancel = cancel.clone();
        self.cloud_sync.account = Some(owner.clone());
        self.cloud_sync.pending = Some(rx);
        self.cloud_sync.phase = Some(phase);
        self.cloud_sync.retry_failed = retry_failed;
        self.cloud_sync.last_attempt = Some(Instant::now());
        if phase == SyncPhase::Progress {
            self.cloud_sync.dirty_at = None;
        }
        self.cloud_sync.status = self
            .i18n
            .t(if phase == SyncPhase::Progress {
                "cloud.progress_syncing"
            } else {
                "cloud.books_syncing"
            })
            .into();
        let ctx = self.last_egui_ctx.clone();
        let count_contributions = self.github_sync_contributions;
        let data_dir = self.data_dir.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let library = Library::read_snapshot(&data_dir)?;
                let journal = Journal::load(&data_dir, &device);
                let prepared = mobile::prepare(
                    &data_dir,
                    library,
                    journal,
                    SyncRequest {
                        token,
                        owner,
                        cancel: cancel.clone(),
                        count_contributions,
                        phase,
                        retry_failed,
                    },
                )?;
                // Rebase on edits made during network I/O. Once committed, the
                // window merges any subsequent edits before publishing the journal.
                let journal = Journal::load(&data_dir, &device);
                if cancel.load(Ordering::SeqCst) {
                    return Err("Sync cancelled".into());
                }
                mobile::commit(&data_dir, journal, prepared)
            })();
            let _ = tx.send(result);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }
    fn refresh_cloud_library(&mut self) -> Result<(), String> {
        self.library = Library::read_snapshot(&self.data_dir)?;
        if self
            .book_path
            .as_ref()
            .is_some_and(|path| !self.library.books.iter().any(|entry| &entry.path == path))
        {
            self.close_book_presentation();
            self.book_path = None;
            self.current_book_hash = None;
            self.book = None;
        } else if let Some(config) = self.book_config.as_mut() {
            if let Some(updated) = Library::load_book_config(&self.data_dir, &config.id)? {
                *config = updated;
            }
        }
        Ok(())
    }

    pub fn cloud_poll(&mut self, ctx: &egui::Context) {
        if !self.github_sync_enabled
            || self.cloud_sync.account.is_some() && self.cloud_sync.account != self.github_username
        {
            self.cloud_sync.stop();
            if !self.cloud_sync.is_syncing() {
                return;
            }
        }
        let result = self
            .cloud_sync
            .pending
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Sync worker stopped".into())),
            });
        if let Some(result) = result {
            let progress_phase = self.cloud_sync.phase == Some(SyncPhase::Progress);
            self.cloud_sync.pending = None;
            // A late cancellation or I/O error can still leave committed
            // books. Refresh only the catalog and the currently open config.
            if let Err(error) = self.refresh_cloud_library() {
                self.error_msg = Some(error);
            }
            let cancelled = self.cloud_sync.cancel.load(Ordering::SeqCst);
            if cancelled && result.is_err() {
                ctx.request_repaint();
                return;
            }
            self.cloud_sync.last_attempt = Some(Instant::now());
            match result {
                Err(error) => {
                    self.cloud_sync.throttled = error.starts_with("RETRY_AFTER:");
                    self.cloud_sync.retry_delay = error
                        .strip_prefix("RETRY_AFTER:")
                        .and_then(|s| s.split(':').next())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(300);
                    self.cloud_sync.needs_auth =
                        error.starts_with("REAUTHORIZE:") || error.contains("login expired");
                    if self.cloud_sync.needs_auth {
                        self.github_repo_authorized = false;
                    }
                    let display_error = error
                        .strip_prefix("RETRY_AFTER:")
                        .and_then(|s| s.split_once(':').map(|(_, message)| message))
                        .unwrap_or(&error);
                    self.cloud_sync.status = if self.cloud_sync.needs_auth {
                        self.i18n.t("cloud.need_auth").into()
                    } else {
                        format!("{}: {display_error}", self.i18n.t("cloud.failed"))
                    };
                }
                Ok(CommittedSync {
                    journal,
                    moved,
                    imported,
                    mut result,
                }) => {
                    self.record_outgoing_progress();
                    if let Some(live) = self.cloud_sync.journal.as_mut() {
                        if let Err(error) = live.own.merge_own(&journal.own) {
                            self.error_msg = Some(error);
                            return;
                        }
                        live.seen.extend(journal.seen);
                        live.applied.extend(journal.applied);
                    } else {
                        self.cloud_sync.journal = Some(journal);
                    }
                    if cancelled {
                        self.cloud_save_journal();
                        self.cloud_sync.last_attempt = None;
                        ctx.request_repaint();
                        return;
                    }
                    self.cloud_sync.throttled = false;
                    self.cloud_sync.needs_auth = false;
                    if self.book.is_some() {
                        self.pending_sync_updates
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .extend(moved.into_iter().filter(|notice| {
                                self.book_path.as_ref() == Some(&notice.path)
                                    && self.current_book_hash.as_ref()
                                        == Some(&notice.record.progress.book_hash)
                            }));
                    }
                    if !progress_phase {
                        self.cloud_sync.completed_at = Some(reader_core::now_secs());
                    }
                    self.github_repo_authorized = true;
                    self.cloud_sync.status = format!(
                        "{} (↑ {}, ↓ {}, {}: {})",
                        self.i18n.t("cloud.done"),
                        result.uploaded,
                        imported,
                        self.i18n.t("cloud.skipped"),
                        result.skipped
                    );
                    self.cloud_sync.retry_delay = result.next_retry_after.unwrap_or(300);
                    self.cloud_sync.failed = std::mem::take(&mut result.failed);
                    if !self.cloud_sync.failed.is_empty() {
                        self.cloud_sync.status.push_str(&format!(
                            " · {}",
                            self.i18n.tf1(
                                "cloud.files_failed",
                                &self.cloud_sync.failed.len().to_string()
                            )
                        ));
                    }
                    if let Some(error) = result.annotation_error {
                        self.cloud_sync.status.push_str(&format!(" · {error}"));
                        self.cloud_sync.retry_delay = 30;
                    }
                    if let Some(error) = result.terminal_error {
                        self.cloud_sync.throttled = error.starts_with("RETRY_AFTER:");
                        self.cloud_sync.retry_delay = error
                            .strip_prefix("RETRY_AFTER:")
                            .and_then(|e| e.split(':').next())
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(300);
                        self.cloud_sync.needs_auth =
                            error.starts_with("REAUTHORIZE:") || error.contains("login expired");
                        self.cloud_sync.status =
                            format!("{}: {error}", self.i18n.t("cloud.failed"));
                    }
                    self.cloud_save_journal();
                    if progress_phase {
                        self.cloud_start_phase(SyncPhase::Books, self.cloud_sync.retry_failed);
                    }
                }
            }
        }
        if self.cloud_sync.pending.is_none()
            && !self.cloud_sync.needs_auth
            && self.cloud_sync.last_attempt.is_none_or(|time| {
                time.elapsed() >= Duration::from_secs(self.cloud_sync.retry_delay.max(1))
                    || (!self.cloud_sync.throttled
                        && self
                            .cloud_sync
                            .dirty_at
                            .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
                        && time.elapsed() >= Duration::from_secs(5))
            })
        {
            self.cloud_start_sync();
        }
        if self.cloud_sync.pending.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        } else {
            ctx.request_repaint_after(Duration::from_secs(if self.cloud_sync.dirty_at.is_some() {
                1
            } else {
                30
            }));
        }
    }
    pub fn render_sync_meter(&self, ui: &mut egui::Ui) {
        if !self.cloud_sync.is_syncing() {
            return;
        }
        let meter = github_sync::sync_meter(&self.data_dir);
        let key = match meter.phase.as_str() {
            "progress" => "cloud.phase_progress",
            "uploading" => "cloud.phase_uploading",
            "downloading" => "cloud.phase_downloading",
            "deleting" => "cloud.phase_deleting",
            "saving" => "cloud.phase_saving",
            _ => "cloud.phase_preparing",
        };
        ui.small(self.i18n.t(key));
        if meter.total > 0 {
            let text = self.i18n.tf(
                "cloud.processed",
                &[
                    &if meter.bytes {
                        format!("{:.1} MiB", meter.completed as f64 / 1048576.0)
                    } else {
                        meter.completed.to_string()
                    },
                    &if meter.bytes {
                        format!("{:.1} MiB", meter.total as f64 / 1048576.0)
                    } else {
                        meter.total.to_string()
                    },
                ],
            );
            ui.add(
                egui::ProgressBar::new(meter.completed as f32 / meter.total as f32)
                    .desired_width(190.)
                    .text(text),
            );
        }
        if !meter.title.is_empty() {
            ui.small(&meter.title);
        }
    }
    pub fn render_github_sync_controls(&mut self, ui: &mut egui::Ui) {
        self.render_sync_meter(ui);
        let enabled_before = self.github_sync_enabled;
        let authorized = self.github_token.is_some()
            && self.github_repo_authorized
            && !self.cloud_sync.needs_auth;
        ui.horizontal(|ui| {
            ui.label(self.i18n.t("cloud.enable"));
            ui.allocate_ui_with_layout(
                egui::vec2(
                    ui.available_width(),
                    super::design::Geometry::CONTROL_HEIGHT,
                ),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    super::design::sync_toggle(
                        ui,
                        &mut self.github_sync_enabled,
                        authorized,
                        self.i18n.t("cloud.enable"),
                    );
                },
            );
        });
        if self.github_sync_enabled != enabled_before {
            if self.github_sync_enabled {
                self.github_prepare_sync();
            } else {
                self.cloud_set_enabled(false);
            }
        }
        ui.horizontal(|ui| {
            ui.label(self.i18n.t("sync.contributions"));
            ui.allocate_ui_with_layout(
                egui::vec2(
                    ui.available_width(),
                    super::design::Geometry::CONTROL_HEIGHT,
                ),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    super::design::sync_toggle(
                        ui,
                        &mut self.github_sync_contributions,
                        self.cloud_sync.pending.is_none(),
                        self.i18n.t("sync.contributions"),
                    );
                },
            );
        });
        ui.label(
            egui::RichText::new(self.i18n.t("sync.contributions_note"))
                .small()
                .color(super::design::Palette::new(self.dark_mode).muted),
        );
        ui.collapsing(self.i18n.t("sync.contributions_details"), |ui| {
            ui.small(self.i18n.t("sync.contributions_detail"));
        });
        ui.allocate_ui_with_layout(
            egui::vec2(
                ui.available_width(),
                super::design::Geometry::CONTROL_HEIGHT,
            ),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if ui
                    .add_enabled(
                        self.github_sync_enabled && self.cloud_sync.pending.is_none(),
                        egui::Button::new(self.i18n.t("cloud.now")),
                    )
                    .clicked()
                {
                    self.cloud_start_sync();
                }
                if self.cloud_sync.pending.is_some() {
                    ui.spinner();
                }
            },
        );
        if self.cloud_sync.needs_auth {
            ui.small(self.i18n.t("cloud.need_auth"));
        }
        if self.github_sync_enabled {
            if !self.cloud_sync.status.is_empty() {
                ui.label(self.i18n.message(&self.cloud_sync.status));
            }
            if !self.cloud_sync.failed.is_empty() {
                ui.collapsing(
                    self.i18n.tf1(
                        "cloud.files_failed",
                        &self.cloud_sync.failed.len().to_string(),
                    ),
                    |ui| {
                        for failure in &self.cloud_sync.failed {
                            ui.label(&failure.title);
                            ui.small(&failure.error);
                        }
                    },
                );
                if ui
                    .add_enabled(
                        self.cloud_sync.pending.is_none() && !self.cloud_sync.throttled,
                        egui::Button::new(self.i18n.t("cloud.retry_files")),
                    )
                    .clicked()
                {
                    self.cloud_start_phase(SyncPhase::Progress, true);
                }
            }
        }
        if let Some(time) = self.cloud_sync.completed_at {
            ui.small(self.i18n.tf1(
                "cloud.last_sync",
                &((reader_core::now_secs().saturating_sub(time)) / 60).to_string(),
            ));
            if let Some(owner) = &self.github_username {
                ui.hyperlink_to(
                    self.i18n.t("cloud.repository"),
                    format!("https://github.com/{owner}/{}", github_sync::REPOSITORY),
                );
            }
        }
        if self.cloud_sync.completed_at.is_none() {
            super::github_account::sync_value_row(
                ui,
                self.i18n.t("sync.last_sync"),
                self.i18n.t("sync.never_synced"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_a_worker_drains_it_before_reusing_the_stage() {
        let root = tempfile::tempdir().unwrap();
        let mut app = ReaderApp::from_data_dir(root.path().to_str().unwrap().to_owned());
        let (tx, rx) = mpsc::channel();
        app.cloud_sync.pending = Some(rx);
        app.cloud_set_enabled(false);
        let ctx = egui::Context::default();
        app.cloud_poll(&ctx);
        assert!(app.cloud_sync.is_syncing());
        tx.send(Err("Sync cancelled".into())).unwrap();
        app.cloud_poll(&ctx);
        assert!(!app.cloud_sync.is_syncing());
        assert!(app.cloud_sync.completed_at.is_none());
        assert!(!app.cloud_sync.status.contains("Sync cancelled"));
    }

    #[test]
    fn completing_after_catalog_invalidation_recovers_the_journal_and_worker_exit() {
        let root = tempfile::tempdir().unwrap();
        let mut app = ReaderApp::from_data_dir(root.path().to_str().unwrap().to_owned());
        app.github_sync_enabled = true;
        app.github_username = Some("tester".into());
        app.cloud_journal_init();
        let own = app.cloud_sync.journal.as_ref().unwrap().own.clone();
        let (tx, rx) = mpsc::channel();
        app.cloud_sync.pending = Some(rx);
        app.cloud_invalidate_journal();
        let data_dir = app.data_dir.clone();
        let epub = include_bytes!("../../../core/tests/fixtures/native-typography.epub");
        let hash = reader_core::bytes_hash(epub);
        // The annotation cache refers to a book that is still being downloaded.
        let remote = tempfile::tempdir().unwrap();
        let remote_root = remote.path().to_str().unwrap();
        let remote_entry = Library::load_from(remote_root)
            .unwrap()
            .add_or_update_from_bytes(remote_root, "Book".into(), epub, 0, None)
            .unwrap();
        let mut config = Library::load_book_config(remote_root, &remote_entry.id)
            .unwrap()
            .unwrap();
        config.bookmarks.push(reader_core::library::Bookmark {
            chapter: 0,
            block: 1,
            created_at: 1,
        });
        config.save(remote_root).unwrap();
        let cache = root.path().join("github-annotations");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join(format!("{}.json", reader_core::bytes_hash(b"tester"))),
            serde_json::to_vec(&serde_json::json!({"schema_version":1,"books":{(hash.clone()):config.annotation_state}})).unwrap()
        ).unwrap();
        let staging = root.path().join("github-sync-staging");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(format!("{hash}.epub")), epub).unwrap();
        let prepared = mobile::PreparedResult {
            owner: "tester".into(),
            own,
            annotation_error: None,
            snapshots: vec![],
            confirmed_archives: Default::default(),
            downloaded: vec![mobile::StagedBook {
                info: reader_core::cloud_sync::CloudBook {
                    hash,
                    title: "New book".into(),
                    size: epub.len() as u64,
                },
            }],
            uploaded: 0,
            skipped: 0,
            failed: vec![],
            next_retry_after: None,
            terminal_error: None,
        };
        let journal = Journal::load(&data_dir, &prepared.own.device_id);
        let lease = reader_core::library::access::lock(&data_dir).unwrap();
        let worker = std::thread::spawn(move || {
            tx.send(mobile::commit(&data_dir, journal, prepared))
                .unwrap();
        });
        let ctx = egui::Context::default();
        app.cloud_poll(&ctx);
        assert!(app.cloud_sync.is_syncing());
        drop(lease);
        worker.join().unwrap();
        assert!(app.library.books.is_empty());
        let committed = Library::read_snapshot(&app.data_dir).unwrap();
        assert_eq!(committed.books.len(), 1);
        let id = &committed.books[0].id;
        let mut local = Library::load_book_config(&app.data_dir, id)
            .unwrap()
            .unwrap();
        assert_eq!(local.bookmarks.len(), 1);
        // A local edit between the worker's send and the next frame must survive.
        app.book_config = Some(local.clone());
        local.bookmarks.push(reader_core::library::Bookmark {
            chapter: 0,
            block: 2,
            created_at: 2,
        });
        local.save(&app.data_dir).unwrap();
        app.cloud_poll(&ctx);
        assert_eq!(app.library.books.len(), 1);
        assert_eq!(app.book_config.as_ref().unwrap().bookmarks.len(), 2);
        assert!(app.cloud_sync.completed_at.is_some());
        assert!(app.cloud_sync.journal.is_some());
        let (tx, rx) = mpsc::channel();
        app.cloud_sync.pending = Some(rx);
        drop(tx);
        app.cloud_poll(&ctx);
        assert!(!app.cloud_sync.is_syncing());
        assert!(app.cloud_sync.status.contains("Sync worker stopped"));
    }
}
