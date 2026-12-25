//! Committed progress notifications move the viewport, never rewrite it from a queue.
use super::reader_navigation::{NavigationKind, ReaderLocation};
use crate::app::ReaderApp;
use std::time::{Duration, Instant};

pub(crate) struct PendingPosition {
    due: Instant,
    modified_ms: u64,
}

impl ReaderApp {
    pub(crate) fn poll_received_progress(&mut self) {
        if self.backup.busy() {
            return;
        }
        let updates: Vec<_> = self
            .pending_sync_updates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        if !updates.is_empty() {
            self.record_outgoing_progress();
        }
        for notice in updates {
            if !self.cloud_accept_progress(&notice.record) {
                continue;
            }
            if self.book_path.as_deref() != Some(notice.path.as_str()) {
                continue;
            }
            let p = &notice.record.progress;
            if self
                .book
                .as_ref()
                .is_none_or(|b| p.chapter >= b.chapters.len())
            {
                continue;
            }
            self.navigate_reader(p.location(), NavigationKind::Remote);
        }
    }

    pub(crate) fn mark_position_restored(&mut self, location: ReaderLocation) {
        self.last_synced = Some(location);
        self.pending_position = None;
    }

    pub(crate) fn schedule_position_save_at(
        &mut self,
        chapter: usize,
        block: usize,
        char_offset: usize,
    ) {
        if self.reader_location()
            == (ReaderLocation {
                chapter,
                block,
                char_offset,
            })
        {
            return;
        }
        self.current_chapter = chapter;
        self.current_block = block;
        self.current_char_offset = char_offset;
        self.queue_position(Duration::from_millis(400));
    }

    fn queue_position(&mut self, delay: Duration) {
        // Bound sustained scrolling to one checkpoint per interval. Keep
        // the first deadline but persist the most recent edit and its time.
        let deadline = Instant::now() + delay;
        let due = self
            .pending_position
            .as_ref()
            .map_or(deadline, |p| p.due.min(deadline));
        self.pending_position = Some(PendingPosition {
            due,
            modified_ms: reader_core::now_millis(),
        });
        if let Some(ctx) = &self.last_egui_ctx {
            ctx.request_repaint_after(delay);
        }
    }

    pub(crate) fn save_position_now(&mut self) {
        self.queue_position(Duration::ZERO);
        self.flush_reading_position_if_due();
    }

    pub(crate) fn flush_reading_position_if_due(&mut self) {
        if self
            .pending_position
            .as_ref()
            .is_some_and(|p| p.due <= Instant::now())
        {
            if let Err(error) = self.flush_reading_position() {
                self.error_msg = Some(error);
            }
        }
    }

    pub(crate) fn flush_reading_position(&mut self) -> Result<(), String> {
        if self.pending_position.is_none() {
            return Ok(());
        }
        self.record_outgoing_progress();
        let Some(pending) = &self.pending_position else {
            return Ok(());
        };
        if let Err(error) = self.persist_reading_position(pending.modified_ms) {
            // A transient disk failure must not lose the edit or change its clock.
            let retry = Duration::from_secs(1);
            if let Some(p) = &mut self.pending_position {
                p.due = Instant::now() + retry;
            }
            if let Some(ctx) = &self.last_egui_ctx {
                ctx.request_repaint_after(retry);
            }
            return Err(error);
        }
        self.pending_position = None;
        Ok(())
    }

    pub(crate) fn record_outgoing_progress(&mut self) {
        let Some(pending) = &self.pending_position else {
            return;
        };
        if self.backup.busy()
            || self
                .reader_navigation
                .pending_remote_from(self.reader_location())
            || self.last_synced == Some(self.reader_location())
        {
            return;
        }
        let modified_ms = pending.modified_ms;
        let Some(hash) = self.current_book_hash.clone() else {
            return;
        };
        let progress = reader_core::sharing::ProgressEntry {
            book_hash: hash,
            title: self
                .book
                .as_ref()
                .map(|b| b.title.clone())
                .unwrap_or_default(),
            chapter: self.current_chapter,
            block: self.current_block,
            char_offset: self.current_char_offset,
            chapter_title: self
                .book
                .as_ref()
                .and_then(|b| b.chapters.get(self.current_chapter))
                .map(|c| c.title.clone()),
            timestamp: modified_ms / 1000,
        };
        if let Some(record) = self.cloud_record_progress(progress, modified_ms) {
            // Preserve this exact event for a deferred disk flush, including same-ms ordering.
            if let Some(pending) = &mut self.pending_position {
                pending.modified_ms = record.version.modified_ms;
            }
            let mut store = self.peer_store.lock().unwrap_or_else(|e| e.into_inner());
            store.merge_record(record);
            store.save(&self.data_dir);
        }
        self.last_synced = Some(self.reader_location());
    }
    fn persist_reading_position(&mut self, modified_ms: u64) -> Result<(), String> {
        let Some(path) = self.book_path.clone() else {
            return Ok(());
        };
        if let Some(record) = self
            .current_book_hash
            .clone()
            .and_then(|hash| self.cloud_stored_progress(&hash))
        {
            // A delayed viewport flush must publish the same selected revision, not invent another.
            if record.progress.location() == self.reader_location() {
                self.library
                    .apply_versioned_position(&self.data_dir, &path, &record)?;
            }
        } else if self.current_book_hash.is_none() {
            let title = self
                .book
                .as_ref()
                .and_then(|b| b.chapters.get(self.current_chapter))
                .map(|c| c.title.clone());
            self.library.apply_position_at(
                &self.data_dir,
                &path,
                self.current_chapter,
                title,
                self.current_block,
                self.current_char_offset,
                modified_ms,
            )?;
        }
        Ok(())
    }
}
