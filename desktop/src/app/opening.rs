//! Book-opening worker lifecycle and publication into the reading session.
use super::{AppView, PendingBookOpen, ReaderApp};
use reader_core::epub::EpubBook;
use std::sync::mpsc::TryRecvError;

impl ReaderApp {
    pub fn open_book_from_path(&mut self, path: &str, chapter: Option<usize>) {
        if self.backup.busy() {
            return;
        }
        if self.pending_book_open.is_some() {
            return;
        }
        if let Err(error) = self.flush_reading_position() {
            self.error_msg = Some(error);
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let source = path.to_owned();
        let ctx = self.last_egui_ctx.clone();
        let index_dir = std::path::Path::new(&self.data_dir).join(".cache/chapter-index");
        self.begin_book_presentation(path);
        let cancel = reader_core::open_operation::Cancellation::default();
        self.pending_book_open = Some(PendingBookOpen {
            path: path.to_owned(),
            chapter,
            result: rx,
            cancel: cancel.clone(),
        });
        std::thread::spawn(move || {
            let result = cancel.run(|| {
                EpubBook::open_cached(&source, &index_dir).and_then(|mut book| {
                    book.load_embedded_fonts()?;
                    let at = chapter
                        .unwrap_or(0)
                        .min(book.chapters.len().saturating_sub(1));
                    book.ensure_chapter_window(
                        at.saturating_sub(1),
                        (at + 2).min(book.chapters.len()),
                    )?;
                    let hash = book.indexed_hash().map(str::to_owned);
                    Ok((book, hash))
                })
            });
            let _ = tx.send(result);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }
    pub fn import_epub_batch(&mut self, paths: Vec<std::path::PathBuf>) {
        if self.pending_batch_import.is_some() {
            return;
        }
        let root = self.data_dir.clone();
        let ctx = self.last_egui_ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending_batch_import = Some(rx);
        std::thread::spawn(move || {
            let mut errors = Vec::new();
            for path in paths {
                let result = (|| -> Result<(), String> {
                    if !path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("epub"))
                    {
                        return Err("Select TXT files one at a time".into());
                    }
                    let mut library = reader_core::library::Library::load_from(&root)?;
                    library.import_epub(&root, &path, None, 0, None)?;
                    Ok(())
                })();
                if let Err(error) = result {
                    errors.push(format!(
                        "{}: {error}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
            let _ = tx.send(errors);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }
    pub(super) fn poll_book_open(&mut self) {
        if let Some(errors) =
            self.pending_batch_import
                .as_ref()
                .and_then(|rx| match rx.try_recv() {
                    Ok(errors) => Some(errors),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(vec!["Book import interrupted".into()]),
                })
        {
            self.pending_batch_import = None;
            self.reload_library();
            self.cloud_invalidate_journal();
            if !errors.is_empty() {
                self.error_msg = Some(errors.join("\n"));
            }
        }

        let Some(open) = self.pending_book_open.as_ref() else {
            return;
        };
        let result = match open.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Cannot open EPUB".into()),
        };
        let path = open.path.clone();
        let chapter = open.chapter;
        self.finish_book_open(&path, chapter, result);
        self.pending_book_open = None;
    }
    pub(super) fn finish_book_open(
        &mut self,
        path: &str,
        chapter: Option<usize>,
        parsed: Result<(EpubBook, Option<String>), String>,
    ) {
        if let Err(error) =
            parsed.and_then(|(book, hash)| self.publish_book(path, chapter, book, hash))
        {
            self.push_feedback_log(format!("[Book] ERROR opening {path}: {error}"));
            self.error_msg = Some(error);
            self.close_book_presentation();
        }
    }

    fn publish_book(
        &mut self,
        path: &str,
        chapter: Option<usize>,
        mut book: EpubBook,
        hash: Option<String>,
    ) -> Result<(), String> {
        self.push_feedback_log(format!(
            "[Book] opened: title={}, chapters={}, fonts={}",
            book.title,
            book.chapters.len(),
            book.fonts.len()
        ));
        let mut ch = self
            .library
            .books
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.last_chapter)
            .or(chapter)
            .unwrap_or(0);
        if !book.chapters.is_empty() {
            ch = ch.min(book.chapters.len() - 1);
        }

        self.cloud_journal_init();
        let initial_title = book.title.clone();
        let initial_chapter_title = book.chapters.get(ch).map(|c| c.title.clone());
        let mut entry = self.library.add_or_update(
            &self.data_dir,
            initial_title,
            path.to_string(),
            ch,
            initial_chapter_title,
        )?;
        if path != entry.path {
            book.relocate_source(std::path::Path::new(&entry.path))?;
        }

        // Registration preserves a fresh persisted locator, including when
        // the shelf snapshot was old. Normalize only an invalid historical
        // chapter here, retaining the previous open-time clamp behavior.
        if !book.chapters.is_empty() && entry.last_chapter >= book.chapters.len() {
            let last = book.chapters.len() - 1;
            self.library.update_position(
                &self.data_dir,
                &entry.path,
                last,
                Some(book.chapters[last].title.clone()),
                0,
                0,
            )?;
            entry = self
                .library
                .books
                .iter()
                .find(|e| e.id == entry.id)
                .cloned()
                .ok_or("Book is no longer in the library")?;
            self.cloud_invalidate_journal();
        }

        self.error_msg = self
            .library
            .set_last_opened(&self.data_dir, &entry.path, reader_core::now_millis())
            .err();
        self.cloud_record_recent();
        self.reader_layout_anchor = None;
        self.panel_reflow_anchor = None;
        self.cancel_page_turn();
        self.reader_chrome = Default::default();
        let font_names: Vec<String> = book.fonts.iter().map(|(name, _)| name.clone()).collect();
        self.embedded_font_names = font_names;
        // Keep the registered system font atlas when the publication's
        // embedded fonts did not change. Rebuilding it on every open
        // blocks the navigation animation even for books without fonts.
        let fonts_changed = self
            .book
            .as_ref()
            .map_or(!book.fonts.is_empty(), |old| old.fonts != book.fonts);
        self.embedded_fonts_registered &= !fonts_changed;
        book.title = entry.title.clone();
        self.reset_book_search();
        self.book = Some(book);
        self.book_config =
            reader_core::library::Library::read_book_config(&self.data_dir, &entry.id);
        self.current_book_hash = hash.or_else(|| self.book_config.as_ref()?.file_hash.clone());
        self.book_path = Some(entry.path.clone());
        ch = entry.last_chapter;
        self.current_chapter = ch;
        self.mark_position_restored(entry.location());
        self.current_block = entry.last_block;
        self.current_char_offset = entry.last_char_offset;
        self.pending_restore_block = Some(entry.last_block);
        self.scroll_to_top = entry.last_block == 0;
        self.pages_dirty = true;
        self.current_page = 0;
        self.view = AppView::Reader;
        // Reset review panel when opening a new book
        self.show_review_panel = false;
        self.review_panel_chapter = None;
        self.review_panel_anchor = None;
        self.review_panel_just_opened = false;
        self.review_panel_scroll_offset = None;
        self.review_panel_show_all = true;
        self.load_reader_navigation();

        self.push_feedback_log(format!(
            "[Book] ready: chapter={}/{}, embedded_fonts={}, path={}",
            ch,
            self.total_chapters(),
            self.embedded_font_names.len(),
            entry.path
        ));
        self.csc_cache.clear();
        self.csc_trigger_window();
        Ok(())
    }
}
