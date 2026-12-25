//! Library management, book cataloging, and metadata parsing.
pub mod access;
pub mod archive;
pub mod categories;
pub mod covers;
mod types;
pub use types::*;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::{
    cloud_progress::{IncomingPosition, VersionedProgress},
    now_secs,
};

fn library_path(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("library.json")
}

fn books_dir(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("books")
}

fn epub_path_for(data_dir: &str, id: &str) -> PathBuf {
    books_dir(data_dir).join(format!("{id}.epub"))
}

fn config_path_for(data_dir: &str, id: &str) -> PathBuf {
    books_dir(data_dir).join(format!("{id}.json"))
}

fn is_uuid_like(s: &str) -> bool {
    Uuid::parse_str(s).is_ok()
}

fn generate_book_id() -> String {
    Uuid::new_v4().to_string()
}

fn derive_id_from_path(path: &str) -> Option<String> {
    let stem = Path::new(path).file_stem()?.to_str()?;
    if is_uuid_like(stem) {
        Some(stem.to_string())
    } else {
        None
    }
}

fn file_hash(path: &str) -> Option<String> {
    crate::file_hash(path).ok()
}

enum ImportSource<'a> {
    File(&'a str, Option<&'a crate::epub::EpubBook>),
    Bytes(&'a [u8]),
}

enum PositionEdit {
    Local,
    Restore,
    Versioned(crate::cloud_progress::ProgressVersion),
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Library {
    pub books: Vec<BookEntry>,
    #[serde(default)]
    pub classification: categories::Classification,
    /// O(1) lookup: path → index in `books`. Rebuilt on load/mutation.
    #[serde(skip)]
    path_index: HashMap<String, usize>,
}

impl BookConfig {
    fn matches_position(
        &self,
        entry: &BookEntry,
        location: ReaderLocation,
        title: Option<&str>,
    ) -> bool {
        entry.location() == location
            && (self.last_chapter, self.last_block, self.last_char_offset)
                == (location.chapter, location.block, location.char_offset)
            && title.is_none_or(|t| entry.last_chapter_title.as_deref() == Some(t))
    }

    fn for_entry(data_dir: &str, entry: &BookEntry) -> Result<Self, String> {
        Ok(
            Library::load_book_config(data_dir, &entry.id)?.unwrap_or_else(|| Self {
                created_at: now_secs(),
                ..Default::default()
            }),
        )
    }

    // Catalog edits own only these fields. Keep annotations, settings, clocks
    // and the loaded snapshot used for field-level conflict resolution.
    fn save_entry(&mut self, data_dir: &str, entry: &BookEntry) -> Result<(), String> {
        if self.epub_path != entry.path {
            self.epub_path.clone_from(&entry.path);
            self.file_hash = None;
            self.metadata = None;
        }
        if self.file_hash.is_none() {
            self.file_hash = file_hash(&entry.path);
        }
        if self.metadata.is_none() {
            self.metadata = crate::epub::EpubBook::read_metadata(&entry.path);
        }
        self.id.clone_from(&entry.id);
        self.title.clone_from(&entry.title);
        self.last_chapter = entry.last_chapter;
        self.last_block = entry.last_block;
        self.last_char_offset = entry.last_char_offset;
        self.last_chapter_title
            .clone_from(&entry.last_chapter_title);
        self.last_opened = entry.last_opened;
        self.updated_at = now_secs();
        self.save(data_dir)
    }
}

impl Library {
    // The root lease serializes mutations, but a previously loaded UI snapshot
    // can still be stale. Refresh before changing membership or locators.
    fn refresh_current(&mut self, data_dir: &str) -> Result<(), String> {
        if let Some(current) = crate::storage::load::<Self>(&library_path(data_dir))? {
            *self = current;
            self.rebuild_index();
        }
        Ok(())
    }
    /// Rebuild the path_index from the current books vec.
    fn rebuild_index(&mut self) {
        self.path_index.clear();
        for (i, b) in self.books.iter().enumerate() {
            self.path_index.insert(b.path.clone(), i);
        }
    }

    fn find_by_path(&self, path: &str) -> Option<usize> {
        self.path_index.get(path).copied()
    }
}

impl Library {
    /// Sharing reads a frozen catalog without running migration or rewriting configs.
    pub fn read_snapshot(data_dir: &str) -> Result<Self, String> {
        let _access = access::lock(data_dir)?;
        let data = match std::fs::read(library_path(data_dir)) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(_) => return Err("Cannot read library catalog".into()),
        };
        let mut library: Self =
            serde_json::from_slice(&data).map_err(|_| "Cannot read library catalog")?;
        library.rebuild_index();
        Ok(library)
    }
    pub fn load_from(data_dir: &str) -> Result<Self, String> {
        let _access = access::lock(data_dir)?;
        let mut library: Self = crate::storage::load(&library_path(data_dir))?.unwrap_or_default();
        library.migrate_to_uuid_storage(data_dir)?;
        library.rebuild_index();
        Ok(library)
    }

    pub fn save_to(&self, data_dir: &str) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        crate::storage::save(&library_path(data_dir), self)
    }

    pub fn add_or_update(
        &mut self,
        data_dir: &str,
        title: String,
        source_path: String,
        chapter: usize,
        chapter_title: Option<String>,
    ) -> Result<BookEntry, String> {
        self.register_book(
            data_dir,
            title,
            ImportSource::File(&source_path, None),
            chapter,
            chapter_title,
        )
    }

    /// Validate new local EPUBs before publishing a catalog entry. Keep the
    /// parsed archive for clients that immediately open the imported book.
    pub fn import_epub(
        &mut self,
        root: &str,
        source: &Path,
        title: Option<String>,
        chapter: usize,
        chapter_title: Option<String>,
    ) -> Result<(BookEntry, crate::epub::EpubBook), String> {
        if source
            .metadata()
            .map_err(|_| "Cannot read selected book")?
            .len()
            > crate::cloud_sync::MAX_DOCUMENT_BYTES
        {
            return Err("Book exceeds 1 GiB".into());
        }
        let book = crate::epub::EpubBook::open_cached(
            source,
            &Path::new(root).join(".cache/chapter-index"),
        )?;
        if book.chapters.is_empty() {
            return Err("EPUB has no readable chapters".into());
        }
        let chapter = chapter.min(book.chapters.len() - 1);
        let source = source.to_str().ok_or("Invalid import path")?;
        let entry = self.register_book(
            root,
            title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| book.title.clone()),
            ImportSource::File(source, Some(&book)),
            chapter,
            chapter_title.or_else(|| Some(book.chapters[chapter].title.clone())),
        )?;
        Ok((entry, book))
    }

    pub fn add_or_update_from_bytes(
        &mut self,
        data_dir: &str,
        title: String,
        bytes: &[u8],
        chapter: usize,
        chapter_title: Option<String>,
    ) -> Result<BookEntry, String> {
        self.register_book(
            data_dir,
            title,
            ImportSource::Bytes(bytes),
            chapter,
            chapter_title,
        )
    }

    fn register_book(
        &mut self,
        data_dir: &str,
        title: String,
        source: ImportSource<'_>,
        chapter: usize,
        chapter_title: Option<String>,
    ) -> Result<BookEntry, String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        let path = match source {
            ImportSource::File(path, _) => Some(path),
            ImportSource::Bytes(_) => None,
        };
        // Reopening a managed path needs no full-book scan. For an external
        // import compare actual files, since cached hashes can be stale.
        let existing = path.and_then(|p| self.find_by_path(p)).or_else(|| {
            let hash = match source {
                ImportSource::File(_, Some(book)) => book.indexed_hash()?.to_owned(),
                ImportSource::File(path, None) => file_hash(path)?,
                ImportSource::Bytes(bytes) => crate::bytes_hash(bytes),
            };
            let size = match source {
                ImportSource::File(path, _) => std::fs::metadata(path).ok()?.len(),
                ImportSource::Bytes(bytes) => bytes.len() as u64,
            };
            self.books.iter().position(|b| {
                std::fs::metadata(&b.path).is_ok_and(|meta| meta.len() == size)
                    && file_hash(&b.path).as_ref() == Some(&hash)
            })
        });
        let id = existing
            .and_then(|i| {
                let book = &self.books[i];
                if is_uuid_like(&book.id) {
                    Some(book.id.clone())
                } else {
                    derive_id_from_path(&book.path)
                }
            })
            .or_else(|| {
                let path = path?;
                derive_id_from_path(path)
                    .filter(|id| Path::new(path) == epub_path_for(data_dir, id))
            })
            .filter(|id| {
                !self
                    .books
                    .iter()
                    .enumerate()
                    .any(|(i, b)| Some(i) != existing && &b.id == id)
            })
            .unwrap_or_else(generate_book_id);

        let managed = epub_path_for(data_dir, &id);
        // Never replace the same file, or an identical managed copy already
        // found by content. An active reader may still hold that archive.
        let same_path = path.is_some_and(|p| Path::new(p) == managed);
        let duplicate = existing.is_some_and(|i| Path::new(&self.books[i].path) == managed);
        if same_path || duplicate {
            if !managed.is_file() {
                return Err("Cannot read selected book".into());
            }
        } else {
            match source {
                ImportSource::File(path, parsed) => {
                    let new_file = !managed.exists();
                    crate::storage::copy_file(Path::new(path), &managed)?;
                    if let Some(book) = parsed {
                        let hash = crate::file_hash(&managed.to_string_lossy());
                        if !hash.is_ok_and(|value| Some(value.as_str()) == book.indexed_hash()) {
                            if new_file {
                                let _ = std::fs::remove_file(&managed);
                            }
                            return Err("Copied EPUB differs from validated source".into());
                        }
                    }
                }
                ImportSource::Bytes(bytes) => crate::storage::replace(&managed, bytes)?,
            }
        }
        if let ImportSource::File(_, Some(book)) = source {
            if !same_path {
                book.relocate_source(&managed)?;
            }
        }
        let path = managed.to_string_lossy().into_owned();
        let entry = if let Some(i) = existing {
            let mut entry = self.books[i].clone();
            entry.id = id;
            entry.path = path;
            if entry.title.trim().is_empty() {
                entry.title = title;
            }
            if entry.last_chapter == chapter && chapter_title.is_some() {
                entry.last_chapter_title = chapter_title;
            }
            entry
        } else {
            BookEntry {
                id,
                title,
                path,
                last_chapter: chapter,
                last_block: 0,
                last_char_offset: 0,
                last_chapter_title: chapter_title,
                last_opened: 0,
            }
        };
        self.write_book_config(data_dir, &entry)?;
        if let Some(i) = existing {
            self.books[i] = entry.clone();
        } else {
            self.books.push(entry.clone());
        }
        self.rebuild_index();
        self.save_to(data_dir)?;
        Ok(entry)
    }

    /// Publish a verified private download on the same volume. Check for a
    /// concurrent import before assigning a fresh managed identity. Never
    /// move an external user-selected file here.
    #[cfg(feature = "github-sync")]
    pub(crate) fn publish_download(
        &mut self,
        root: &str,
        staged: &Path,
        info: &crate::cloud_sync::CloudBook,
        metadata: Option<crate::epub::EpubMetadata>,
    ) -> Result<BookEntry, String> {
        let _lease = access::lock(root)?;
        let mut current = Self::read_snapshot(root)?;
        for entry in &current.books {
            if std::fs::metadata(&entry.path).is_ok_and(|m| m.len() == info.size)
                && file_hash(&entry.path).as_ref() == Some(&info.hash)
            {
                let existing = entry.clone();
                *self = current;
                return Ok(existing);
            }
        }
        let id = generate_book_id();
        let managed = epub_path_for(root, &id);
        let entry = BookEntry {
            id,
            title: info.title.clone(),
            path: managed.to_string_lossy().into_owned(),
            last_chapter: 0,
            last_block: 0,
            last_char_offset: 0,
            last_chapter_title: None,
            last_opened: 0,
        };
        let mut config = BookConfig {
            created_at: now_secs(),
            epub_path: entry.path.clone(),
            file_hash: Some(info.hash.clone()),
            metadata,
            ..Default::default()
        };
        let config_path = config_path_for(root, &entry.id);
        if managed.exists() || config_path.exists() {
            return Err("Download destination already exists".into());
        }
        std::fs::rename(staged, &managed).map_err(|_| "Cannot install staged download")?;
        current.books.push(entry.clone());
        current.rebuild_index();
        if let Err(error) = config
            .save_entry(root, &entry)
            .and_then(|_| current.save_to(root))
        {
            let _ = std::fs::remove_file(config_path);
            let _ = std::fs::remove_file(managed);
            return Err(error);
        }
        *self = current;
        Ok(entry)
    }

    pub fn hide_by_path(&mut self, data_dir: &str, path: &str) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.hide_paths(
            data_dir,
            &std::collections::HashSet::from([path.to_owned()]),
        )?;
        Ok(())
    }
    pub fn hide_paths(
        &mut self,
        data_dir: &str,
        paths: &std::collections::HashSet<String>,
    ) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        let before = self.books.len();
        self.books.retain(|e| !paths.contains(&e.path));
        if self.books.len() != before {
            self.rebuild_index();
            self.save_to(data_dir)?;
        }
        Ok(())
    }
    pub fn restore_entry(&mut self, data_dir: &str, entry: BookEntry) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        if !self.books.iter().any(|e| e.id == entry.id) {
            self.write_book_config(data_dir, &entry)?;
            self.books.push(entry);
        }
        self.rebuild_index();
        self.save_to(data_dir)?;
        Ok(())
    }

    pub fn remove(&mut self, data_dir: &str, idx: usize) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        let target = self.books.get(idx).map(|entry| entry.id.clone());
        self.refresh_current(data_dir)?;
        let Some(idx) = target.and_then(|id| self.books.iter().position(|entry| entry.id == id))
        else {
            return Ok(());
        };
        if idx < self.books.len() {
            let entry = self.books.remove(idx);
            self.rebuild_index();
            if let Err(error) = self.save_to(data_dir) {
                self.books.insert(idx, entry);
                self.rebuild_index();
                return Err(error);
            }
            self.remove_entry_files(data_dir, &entry);
        }
        Ok(())
    }

    /// Change the display title while retaining storage identity and reading data.
    pub fn rename_book(
        &mut self,
        data_dir: &str,
        id: &str,
        title: &str,
    ) -> Result<BookEntry, String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        let title = title.trim();
        if title.is_empty() {
            return Err("Book name cannot be empty".into());
        }
        let idx = self
            .books
            .iter()
            .position(|e| e.id == id)
            .ok_or("Book is no longer in the library")?;
        let mut config =
            Self::read_book_config(data_dir, id).ok_or("Cannot read book configuration")?;
        let mut renamed = self.clone();
        renamed.books[idx].title = title.to_owned();
        config.title = title.to_owned();
        config.updated_at = now_secs();
        let config_path = config_path_for(data_dir, id);
        let old_config = std::fs::read(&config_path).map_err(|e| e.to_string())?;
        let result = (|| {
            crate::storage::save(&config_path, &config)?;
            if let Err(e) = renamed.save_to(data_dir) {
                let _ = crate::storage::replace(&config_path, &old_config);
                return Err(e.to_string());
            }
            Ok(())
        })();
        result?;
        *self = renamed;
        Ok(self.books[idx].clone())
    }

    /// Import verified share files as new identities. Existing content stays untouched.
    pub fn import_shared_books(
        &mut self,
        data_dir: &str,
        incoming: &[(String, String, PathBuf)],
    ) -> Result<(Vec<BookEntry>, usize), String> {
        let _access = access::lock(data_dir)?;
        self.import_shared_books_checked(data_dir, incoming, || Ok(()), |_| {})
    }
    pub fn import_shared_books_checked(
        &mut self,
        data_dir: &str,
        incoming: &[(String, String, PathBuf)],
        check: impl Fn() -> Result<(), String>,
        copied: impl Fn(u64),
    ) -> Result<(Vec<BookEntry>, usize), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        use sha2::{Digest, Sha256};
        use std::io::{Read, Write};
        let checked_hash = |path: &Path| -> Result<String, String> {
            let mut file =
                std::fs::File::open(path).map_err(|_| "Cannot read book for verification")?;
            let mut hasher = Sha256::new();
            let mut buffer = [0; 65536];
            loop {
                check()?;
                let n = file
                    .read(&mut buffer)
                    .map_err(|_| "Cannot read book for verification")?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
            }
            Ok(format!("{:x}", hasher.finalize()))
        };
        let mut known = HashSet::new();
        for entry in &self.books {
            check()?;
            if let Ok(hash) = checked_hash(Path::new(&entry.path)) {
                known.insert(hash);
            }
            check()?;
        }
        let mut next = self.clone();
        let mut created = Vec::new();
        let mut imported = Vec::new();
        let mut skipped = 0;
        std::fs::create_dir_all(books_dir(data_dir))
            .map_err(|_| "Cannot create library storage")?;
        let result = (|| -> Result<(), String> {
            for (title, hash, source) in incoming {
                check()?;
                if !crate::cloud_sync::valid_hash(hash) || &checked_hash(source)? != hash {
                    return Err("Received book checksum does not match".into());
                }
                if !known.insert(hash.clone()) {
                    skipped += 1;
                    continue;
                }
                let id = generate_book_id();
                let path = epub_path_for(data_dir, &id);
                let mut input =
                    std::fs::File::open(source).map_err(|_| "Cannot read received book")?;
                let mut output = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .map_err(|_| "Cannot import received book")?;
                created.push((path.clone(), config_path_for(data_dir, &id)));
                let mut buffer = [0; 65536];
                loop {
                    check()?;
                    let n = input
                        .read(&mut buffer)
                        .map_err(|_| "Cannot import received book")?;
                    if n == 0 {
                        break;
                    }
                    output
                        .write_all(&buffer[..n])
                        .map_err(|_| "Cannot import received book")?;
                    copied(n as u64);
                }
                output
                    .sync_all()
                    .map_err(|_| "Cannot import received book")?;
                check()?;
                let entry = BookEntry {
                    id,
                    title: title.clone(),
                    path: path.to_string_lossy().into_owned(),
                    last_chapter: 0,
                    last_block: 0,
                    last_char_offset: 0,
                    last_chapter_title: None,
                    last_opened: 0,
                };
                next.books.push(entry.clone());
                next.write_book_config(data_dir, &entry)?;
                check()?;
                let cfg = Self::read_book_config(data_dir, &entry.id)
                    .ok_or("Cannot save received book configuration")?;
                if cfg.file_hash.as_ref() != Some(hash) {
                    return Err("Cannot verify imported book".into());
                }
                imported.push(entry);
            }
            check()?;
            next.save_to(data_dir)
        })();
        if let Err(error) = result {
            for (epub, config) in created {
                let _ = std::fs::remove_file(epub);
                let _ = std::fs::remove_file(crate::storage::backup_path(&config));
                let _ = std::fs::remove_file(config);
            }
            return Err(error);
        }
        next.rebuild_index();
        *self = next;
        Ok((imported, skipped))
    }

    pub fn remove_by_path(&mut self, data_dir: &str, path: &str) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        if let Some(idx) = self.find_by_path(path) {
            let entry = self.books.remove(idx);
            self.rebuild_index();
            if let Err(error) = self.save_to(data_dir) {
                self.books.insert(idx, entry);
                self.rebuild_index();
                return Err(error);
            }
            self.remove_entry_files(data_dir, &entry);
        }
        Ok(())
    }

    pub fn update_chapter(
        &mut self,
        data_dir: &str,
        path: &str,
        chapter: usize,
        chapter_title: Option<String>,
    ) -> Result<(), String> {
        self.update_position(data_dir, path, chapter, chapter_title, 0, 0)
    }

    pub fn update_position(
        &mut self,
        data_dir: &str,
        path: &str,
        chapter: usize,
        chapter_title: Option<String>,
        block: usize,
        char_offset: usize,
    ) -> Result<(), String> {
        self.commit_position(
            data_dir,
            path,
            ReaderLocation {
                chapter,
                block,
                char_offset,
            },
            chapter_title,
            PositionEdit::Local,
        )
        .map(|_| ())
    }

    /// Applying a locator from another device must not create a reading event.
    pub fn apply_position(
        &mut self,
        data_dir: &str,
        path: &str,
        chapter: usize,
        chapter_title: Option<String>,
        block: usize,
        char_offset: usize,
    ) -> Result<(), String> {
        self.commit_position(
            data_dir,
            path,
            ReaderLocation {
                chapter,
                block,
                char_offset,
            },
            chapter_title,
            PositionEdit::Restore,
        )
        .map(|_| ())
    }

    /// Apply a selected reading edit with its captured clock, never a sync/save clock.
    /// Late queued edits cannot replace a newer persisted locator revision.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_position_at(
        &mut self,
        data_dir: &str,
        path: &str,
        chapter: usize,
        chapter_title: Option<String>,
        block: usize,
        char_offset: usize,
        modified_ms: u64,
    ) -> Result<bool, String> {
        self.commit_position(
            data_dir,
            path,
            ReaderLocation {
                chapter,
                block,
                char_offset,
            },
            chapter_title,
            PositionEdit::Versioned(crate::cloud_progress::ProgressVersion {
                modified_ms,
                device: String::new(),
                legacy: false,
            }),
        )
    }

    /// Publish a selected edit without changing its original author or precision.
    /// Membership and version are rechecked under the same root lease as the write.
    pub fn apply_versioned_position(
        &mut self,
        data_dir: &str,
        path: &str,
        record: &crate::cloud_progress::VersionedProgress,
    ) -> Result<bool, String> {
        self.commit_position(
            data_dir,
            path,
            record.progress.location(),
            record.progress.chapter_title.clone(),
            PositionEdit::Versioned(record.version.clone()),
        )
    }

    /// Check the content identity while validating a moved position. Decode
    /// outside the library lease, then decide movement against the live catalog.
    pub fn apply_incoming(
        &mut self,
        root: &str,
        path: &str,
        record: &VersionedProgress,
    ) -> Result<IncomingPosition, String> {
        use IncomingPosition::*;
        let location = record.progress.location();
        let mut validated = false;
        loop {
            let lease = access::lock(root)?;
            self.refresh_current(root)?;
            let Some(index) = self.find_by_path(path) else {
                return Ok(Superseded);
            };
            let changed = self.books[index].location() != location;
            if changed && !validated {
                drop(lease);
                let cache = Path::new(root).join(".cache/chapter-index");
                if !crate::epub::EpubBook::open_cached(path, &cache).is_ok_and(|book| {
                    book.indexed_hash() == Some(record.progress.book_hash.as_str())
                        && crate::cloud_progress::validate_position(&book, &record.progress)
                }) {
                    return Ok(Invalid);
                }
                validated = true;
                continue;
            }
            if !self.write_position(
                root,
                index,
                location,
                record.progress.chapter_title.clone(),
                PositionEdit::Versioned(record.version.clone()),
            )? {
                return Ok(Superseded);
            }
            return Ok(if changed { Moved } else { Unchanged });
        }
    }

    /// A GitHub snapshot includes the entire shelf, including untouched books.
    /// Skip only exact persisted matches. Every actual change still goes through
    /// apply_incoming, which refreshes membership and versions under the lease.
    #[cfg(feature = "github-sync")]
    pub(crate) fn position_already_saved(
        &self,
        root: &str,
        path: &str,
        record: &VersionedProgress,
    ) -> bool {
        let Some(index) = self.find_by_path(path) else {
            return false;
        };
        let entry = &self.books[index];
        let p = &record.progress;
        if entry.location() != p.location() {
            return false;
        }
        let Some(config) = Self::read_book_config(root, &entry.id) else {
            return false;
        };
        config.file_hash.as_ref() == Some(&p.book_hash)
            && config.matches_position(entry, p.location(), p.chapter_title.as_deref())
            && match config.reading_version() {
                Some(version) => version == record.version,
                None => {
                    record.version.legacy
                        && record.version.modified_ms == 0
                        && p.location() == ReaderLocation::default()
                }
            }
    }

    fn commit_position(
        &mut self,
        data_dir: &str,
        path: &str,
        location: ReaderLocation,
        title: Option<String>,
        edit: PositionEdit,
    ) -> Result<bool, String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        let Some(i) = self.find_by_path(path) else {
            return Ok(false);
        };
        self.write_position(data_dir, i, location, title, edit)
    }

    // Caller owns the catalog lease and resolves the index after refreshing it.
    fn write_position(
        &mut self,
        data_dir: &str,
        i: usize,
        location: ReaderLocation,
        title: Option<String>,
        edit: PositionEdit,
    ) -> Result<bool, String> {
        let mut entry = self.books[i].clone();
        let mut cfg = BookConfig::for_entry(data_dir, &entry)?;
        let version = match edit {
            PositionEdit::Local if entry.location() != location => {
                Some(crate::cloud_progress::ProgressVersion {
                    modified_ms: crate::now_millis(),
                    device: String::new(),
                    legacy: false,
                })
            }
            PositionEdit::Local | PositionEdit::Restore => None,
            PositionEdit::Versioned(version) => {
                let saved = cfg.reading_version();
                if saved.as_ref().is_some_and(|v| v > &version) {
                    return Ok(false);
                }
                if saved.as_ref() == Some(&version)
                    && cfg.matches_position(&entry, location, title.as_deref())
                {
                    return Ok(true);
                }
                Some(version)
            }
        };
        if let Some(v) = version {
            entry.last_opened = entry.last_opened.max(v.modified_ms);
            cfg.position_modified_ms = v.modified_ms;
            cfg.position_version = Some(v);
        }
        if title.is_some() || entry.last_chapter != location.chapter {
            entry.last_chapter_title = title;
        }
        entry.last_chapter = location.chapter;
        entry.last_block = location.block;
        entry.last_char_offset = location.char_offset;
        cfg.save_entry(data_dir, &entry)?;
        self.books[i] = entry;
        self.save_to(data_dir)?;
        Ok(true)
    }

    /// The caller supplies the originating reading time, never the sync time.
    pub fn set_last_opened(
        &mut self,
        data_dir: &str,
        path: &str,
        at_ms: u64,
    ) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        if let Some(idx) = self.find_by_path(path) {
            if self.books[idx].last_opened >= at_ms {
                return Ok(());
            }
            self.books[idx].last_opened = at_ms;
            self.write_book_config(data_dir, &self.books[idx])?;
            self.save_to(data_dir)?;
        }
        Ok(())
    }

    /// Batch remote history projection: write the catalog once, not once per book.
    pub fn apply_reading_times(
        &mut self,
        data_dir: &str,
        times: &std::collections::BTreeMap<String, u64>,
    ) -> Result<(), String> {
        let _access = access::lock(data_dir)?;
        self.refresh_current(data_dir)?;
        let mut changed = false;
        for (path, at) in times {
            if let Some(idx) = self.find_by_path(path) {
                if self.books[idx].last_opened < *at {
                    self.books[idx].last_opened = *at;
                    self.write_book_config(data_dir, &self.books[idx])?;
                    changed = true;
                }
            }
        }
        if changed {
            self.save_to(data_dir)?;
        }
        Ok(())
    }

    pub fn sorted_indices_by_recent(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.books.len()).collect();
        indices.sort_by(|&a, &b| {
            self.books[b]
                .last_opened
                .cmp(&self.books[a].last_opened)
                .then_with(|| self.books[a].title.cmp(&self.books[b].title))
        });
        indices
    }

    pub fn read_book_config(data_dir: &str, id: &str) -> Option<BookConfig> {
        Self::load_book_config(data_dir, id).ok().flatten()
    }

    pub fn load_book_config(data_dir: &str, id: &str) -> Result<Option<BookConfig>, String> {
        let _access = access::lock(data_dir)?;
        crate::annotations::load_config(data_dir, id)
    }

    fn migrate_to_uuid_storage(&mut self, data_dir: &str) -> Result<(), String> {
        let mut changed = false;
        std::fs::create_dir_all(books_dir(data_dir))
            .map_err(|e| format!("Cannot create storage: {e}"))?;

        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut migrated = Vec::new();

        for mut entry in std::mem::take(&mut self.books) {
            let original = entry.clone();
            let mut id = if !entry.id.is_empty() && is_uuid_like(&entry.id) {
                entry.id.clone()
            } else {
                derive_id_from_path(&entry.path).unwrap_or_else(generate_book_id)
            };
            let current = PathBuf::from(&entry.path);
            // An old catalog is not authority to overwrite an orphaned managed
            // book. Allocate another identity when those bytes differ.
            loop {
                let destination = epub_path_for(data_dir, &id);
                let occupied_by_other_bytes = current != destination
                    && current.is_file()
                    && destination.is_file()
                    && crate::file_hash(&current.to_string_lossy())?
                        != crate::file_hash(&destination.to_string_lossy())?;
                if !seen_ids.contains(&id) && !occupied_by_other_bytes {
                    break;
                }
                id = generate_book_id();
            }
            seen_ids.insert(id.clone());
            if id != entry.id {
                entry.id = id.clone();
                changed = true;
            }
            let managed_epub = epub_path_for(data_dir, &id);
            if current != managed_epub {
                if current.exists() {
                    crate::storage::copy_file(&current, &managed_epub)?;
                }
                if managed_epub.exists() {
                    entry.path = managed_epub.to_string_lossy().to_string();
                    changed = true;
                }
            }

            if !PathBuf::from(&entry.path).exists() {
                changed = true;
                continue;
            }

            if !seen_paths.insert(entry.path.clone()) {
                changed = true;
                continue;
            }

            if original.id != entry.id
                || original.path != entry.path
                || original.last_opened != entry.last_opened
                || !config_path_for(data_dir, &entry.id).exists()
            {
                self.write_book_config(data_dir, &entry)?;
            }
            migrated.push(entry);
        }

        self.books = migrated;
        if changed {
            self.save_to(data_dir)?;
        }
        Ok(())
    }

    fn write_book_config(&self, data_dir: &str, entry: &BookEntry) -> Result<(), String> {
        BookConfig::for_entry(data_dir, entry)?.save_entry(data_dir, entry)
    }

    fn remove_entry_files(&self, data_dir: &str, entry: &BookEntry) {
        let epub_path = PathBuf::from(&entry.path);
        if let Err(e) = std::fs::remove_file(&epub_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[Library] failed to remove epub {:?}: {}", epub_path, e);
            }
        }

        let id = if !entry.id.is_empty() {
            entry.id.clone()
        } else {
            derive_id_from_path(&entry.path).unwrap_or_default()
        };

        if !id.is_empty() {
            let config = config_path_for(data_dir, &id);
            let _ = std::fs::remove_file(crate::storage::backup_path(&config));
            let _ = std::fs::remove_file(config);
            let managed_epub = epub_path_for(data_dir, &id);
            if managed_epub != epub_path {
                let _ = std::fs::remove_file(managed_epub);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_entry(id: &str, path: &Path) -> BookEntry {
        BookEntry {
            id: id.into(),
            title: "Legacy book".into(),
            path: path.to_string_lossy().into(),
            last_chapter: 0,
            last_block: 0,
            last_char_offset: 0,
            last_chapter_title: None,
            last_opened: 0,
        }
    }
    #[test]
    fn migration_preserves_an_existing_managed_file_with_different_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let id = "f55b0ce4-7b45-4e58-83f1-164dfb8b19ee";
        std::fs::create_dir_all(books_dir(root)).unwrap();
        let external = dir.path().join("legacy.epub");
        std::fs::write(&external, b"legacy bytes").unwrap();
        let occupied = epub_path_for(root, id);
        std::fs::write(&occupied, b"owned bytes").unwrap();
        let mut library = Library::default();
        library.books.push(legacy_entry(id, &external));
        library.save_to(root).unwrap();
        let migrated = Library::load_from(root).unwrap();
        assert_eq!(migrated.books.len(), 1);
        assert_ne!(migrated.books[0].id, id);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"owned bytes");
        assert_eq!(
            std::fs::read(&migrated.books[0].path).unwrap(),
            b"legacy bytes"
        );
        assert_eq!(std::fs::read(&external).unwrap(), b"legacy bytes");
        assert_eq!(
            Library::load_from(root).unwrap().books[0].id,
            migrated.books[0].id
        );
    }
    #[test]
    fn migration_copy_failure_is_returned_and_catalog_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let id = "ab09de94-45b4-48f6-9ad8-7c1a13400df5";
        std::fs::create_dir_all(books_dir(root)).unwrap();
        let external = dir.path().join("legacy.epub");
        std::fs::write(&external, b"retained bytes").unwrap();
        // A directory at the destination makes atomic publication fail without
        // relying on platform-specific permissions or exhausting the device.
        let destination = epub_path_for(root, id);
        std::fs::create_dir(&destination).unwrap();
        let mut library = Library::default();
        library.books.push(legacy_entry(id, &external));
        library.save_to(root).unwrap();
        let before = std::fs::read(library_path(root)).unwrap();
        assert!(Library::load_from(root).is_err());
        assert_eq!(std::fs::read(library_path(root)).unwrap(), before);
        assert_eq!(std::fs::read(&external).unwrap(), b"retained bytes");
        assert!(destination.is_dir());
        assert!(!config_path_for(root, id).exists());
    }

    #[test]
    fn validated_import_preserves_the_managed_file_and_rebinds_lazy_chapters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::default();
        let source = dir.path().join("selected.epub");
        std::fs::write(&source, b"not a book").unwrap();
        assert!(library.import_epub(root, &source, None, 0, None).is_err());
        assert!(Library::load_from(root).unwrap().books.is_empty());
        std::fs::write(
            &source,
            include_bytes!("../../tests/fixtures/native-typography.epub"),
        )
        .unwrap();
        let (entry, _) = library
            .import_epub(root, &source, Some("Renamed".into()), 0, None)
            .unwrap();
        library
            .update_position(root, &entry.path, 0, None, 1, 2)
            .unwrap();
        let (same, book) = library.import_epub(root, &source, None, 0, None).unwrap();
        std::fs::remove_file(source).unwrap();
        assert_eq!(same.id, entry.id);
        assert_eq!(same.title, "Renamed");
        assert_eq!((same.last_block, same.last_char_offset), (1, 2));
        assert_eq!(library.books.len(), 1);
        assert!(!book.chapter(0).unwrap().blocks.is_empty());
    }

    #[test]
    fn external_uuid_filename_cannot_overwrite_another_owned_book() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let original = library
            .add_or_update_from_bytes(root, "Original".into(), b"original bytes", 0, None)
            .unwrap();
        let incoming = dir.path().join(format!("{}.epub", original.id));
        std::fs::write(&incoming, b"different bytes").unwrap();
        let added = library
            .add_or_update(
                root,
                "Incoming".into(),
                incoming.to_string_lossy().into_owned(),
                0,
                None,
            )
            .unwrap();
        assert_ne!(original.id, added.id);
        assert_eq!(std::fs::read(&original.path).unwrap(), b"original bytes");
        assert_eq!(std::fs::read(added.path).unwrap(), b"different bytes");
        assert_eq!(Library::load_from(root).unwrap().books.len(), 2);
    }

    #[test]
    fn corrupt_catalog_recovers_annotations_and_never_becomes_an_empty_shelf() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let entry = library
            .add_or_update_from_bytes(root, "Saved".into(), b"owned book", 0, None)
            .unwrap();
        let mut config = Library::load_book_config(root, &entry.id).unwrap().unwrap();
        config.bookmarks.push(Bookmark {
            chapter: 0,
            block: 1,
            created_at: 1,
        });
        config.save(root).unwrap();
        config.notes.push(Note {
            highlight_id: "saved".into(),
            content: "retained".into(),
            created_at: 1,
            updated_at: 1,
        });
        config.save(root).unwrap();
        std::fs::write(library_path(root), b"interrupted catalog").unwrap();
        std::fs::write(config_path_for(root, &entry.id), b"interrupted annotations").unwrap();
        let restored = Library::load_from(root).unwrap();
        assert_eq!(restored.books.len(), 1);
        let restored = Library::load_book_config(root, &entry.id).unwrap().unwrap();
        assert_eq!(restored.bookmarks.len(), 1);
        assert!(restored.notes.is_empty()); // The last complete backup precedes the final edit.
        assert_eq!(std::fs::read(entry.path).unwrap(), b"owned book");
    }

    #[test]
    fn byte_import_repairs_an_invalid_catalog_id_before_writing_owned_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let original = add_snapshot_book(&mut library, root, "alpha");
        let victim = dir.path().join("outside.epub");
        std::fs::write(&victim, b"other").unwrap();
        library.books[0].id = "../outside".into();
        library.save_to(root).unwrap();
        let entry = library
            .add_or_update_from_bytes(root, "again".into(), b"alpha", 0, None)
            .unwrap();
        assert_eq!(entry.id, original.id);
        assert_eq!(std::fs::read(victim).unwrap(), b"other");
        assert_eq!(library.books.len(), 1);
    }

    #[test]
    fn unrecoverable_catalog_refuses_import_without_writing_owned_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::write(library_path(root), b"damaged").unwrap();
        assert!(Library::load_from(root).is_err());
        let mut library = Library::default();
        assert!(library
            .add_or_update_from_bytes(root, "New".into(), b"book", 0, None)
            .is_err());
        assert!(library.books.is_empty());
        assert_eq!(std::fs::read(library_path(root)).unwrap(), b"damaged");
        assert!(
            !books_dir(root).exists()
                || std::fs::read_dir(books_dir(root)).unwrap().next().is_none()
        );
    }

    #[test]
    fn failed_catalog_save_cannot_delete_a_book_or_its_annotations() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let entry = library
            .add_or_update_from_bytes(root, "Saved".into(), b"owned book", 0, None)
            .unwrap();
        std::fs::remove_file(crate::storage::backup_path(&library_path(root))).unwrap();
        std::fs::create_dir(crate::storage::backup_path(&library_path(root))).unwrap();
        assert!(library.remove(root, 0).is_err());
        assert_eq!(library.books.len(), 1);
        assert!(config_path_for(root, &entry.id).is_file());
        assert_eq!(std::fs::read(entry.path).unwrap(), b"owned book");
    }

    fn test_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "rust_epub_reader_{name}_{}_{}",
            std::process::id(),
            now_secs()
        ))
    }

    #[test]
    fn old_library_json_defaults_locator_to_chapter_start() {
        let json = r#"{
            "books": [{
                "id": "",
                "title": "Legacy",
                "path": "legacy.epub",
                "last_chapter": 7,
                "last_opened": 1
            }]
        }"#;
        let library: Library = serde_json::from_str(json).unwrap();
        assert_eq!(library.books[0].last_chapter, 7);
        assert_eq!(library.books[0].last_block, 0);
        assert_eq!(library.books[0].last_char_offset, 0);
    }

    #[test]
    fn rename_survives_reopen_and_retains_identity_and_reading_data() {
        let dir = test_dir("rename_round_trip");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.epub");
        std::fs::write(&source, b"unchanged epub contents").unwrap();
        let root = dir.to_string_lossy().to_string();
        let mut library = Library::default();
        let entry = library
            .add_or_update(
                &root,
                "Original".into(),
                source.to_string_lossy().into(),
                2,
                None,
            )
            .unwrap();
        library
            .update_position(&root, &entry.path, 2, Some("Chapter".into()), 9, 3)
            .unwrap();
        let before =
            serde_json::to_value(Library::read_book_config(&root, &entry.id).unwrap()).unwrap();
        let renamed = library
            .rename_book(&root, &entry.id, "  中文 Book 📚  ")
            .unwrap();
        assert_eq!(renamed.id, entry.id);
        assert_eq!(renamed.path, entry.path);
        assert_eq!(renamed.last_block, 9);
        assert_eq!(renamed.last_char_offset, 3);
        let mut after =
            serde_json::to_value(Library::read_book_config(&root, &entry.id).unwrap()).unwrap();
        assert_eq!(after["title"], "中文 Book 📚");
        after["title"] = before["title"].clone();
        after["updated_at"] = before["updated_at"].clone();
        assert_eq!(after, before);
        let mut reloaded = Library::load_from(&root).unwrap();
        let reopened = reloaded
            .add_or_update(&root, "Original".into(), entry.path.clone(), 2, None)
            .unwrap();
        assert_eq!(reopened.title, "中文 Book 📚");
        assert_eq!(
            std::fs::read(&entry.path).unwrap(),
            b"unchanged epub contents"
        );
        assert!(reloaded.rename_book(&root, &entry.id, "  ").is_err());
        assert_eq!(reloaded.books[0].title, "中文 Book 📚");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn add_snapshot_book(library: &mut Library, root: &str, name: &str) -> BookEntry {
        library
            .add_or_update_from_bytes(root, name.into(), name.as_bytes(), 0, None)
            .unwrap()
    }
    #[test]
    fn reopening_or_reimporting_from_a_stale_snapshot_keeps_the_latest_locator() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut stale = Library::load_from(root).unwrap();
        let entry = add_snapshot_book(&mut stale, root, "alpha");
        let mut current = Library::load_from(root).unwrap();
        current
            .apply_position_at(root, &entry.path, 7, Some("Latest".into()), 3, 8, 2000)
            .unwrap();
        let reopened = stale
            .add_or_update(
                root,
                "alpha".into(),
                entry.path.clone(),
                0,
                Some("Old".into()),
            )
            .unwrap();
        assert_eq!(
            (
                reopened.last_chapter,
                reopened.last_block,
                reopened.last_char_offset
            ),
            (7, 3, 8)
        );
        assert_eq!(reopened.last_chapter_title.as_deref(), Some("Latest"));
        let duplicate = stale
            .add_or_update_from_bytes(root, "alpha".into(), b"alpha", 0, None)
            .unwrap();
        assert_eq!(
            (
                duplicate.last_chapter,
                duplicate.last_block,
                duplicate.last_char_offset
            ),
            (7, 3, 8)
        );
    }

    #[test]
    fn typed_reading_versions_resolve_ties_and_legacy_future_clocks_without_reopen_promotion() {
        use crate::{
            cloud_progress::{ProgressVersion, VersionedProgress},
            cloud_sync::SyncJournal,
            sharing::ProgressEntry,
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let mut library = Library::load_from(root).unwrap();
        let entry = add_snapshot_book(&mut library, root, "alpha");
        let hash = Library::read_book_config(root, &entry.id)
            .unwrap()
            .file_hash
            .unwrap();
        let mut record = VersionedProgress {
            progress: ProgressEntry {
                book_hash: hash.clone(),
                title: "Alpha".into(),
                chapter: 9,
                block: 0,
                char_offset: 0,
                chapter_title: None,
                timestamp: 9999999999,
            },
            version: ProgressVersion {
                modified_ms: 9999999999000,
                device: "old-device".into(),
                legacy: true,
            },
        };
        assert!(library
            .apply_versioned_position(root, &entry.path, &record)
            .unwrap());
        record.version = ProgressVersion {
            modified_ms: 2000,
            device: "A".into(),
            legacy: false,
        };
        record.progress.chapter = 2;
        assert!(
            library
                .apply_versioned_position(root, &entry.path, &record)
                .unwrap(),
            "Real reading must supersede inflated legacy clock"
        );
        record.version.device = "B".into();
        record.progress.chapter = 3;
        assert!(library
            .apply_versioned_position(root, &entry.path, &record)
            .unwrap());
        let winner = record.clone();
        record.version.device = "A".into();
        record.progress.chapter = 8;
        assert!(!library
            .apply_versioned_position(root, &entry.path, &record)
            .unwrap());
        library
            .set_last_opened(root, &entry.path, 9999999999999)
            .unwrap();
        let mut journal = SyncJournal::load(root, "relay");
        journal.seed_entry(root, &library.books[0]);
        assert_eq!(journal.own.progress_version(&hash), winner.version);
        assert_eq!(journal.own.progress[&hash].chapter, 3);
    }

    #[test]
    fn position_edit_clock_is_independent_from_reopen_time_and_rejects_delayed_edits() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_str().unwrap();
        let mut library = Library::default();
        let entry = add_snapshot_book(&mut library, root, "alpha");
        assert!(library
            .apply_position_at(root, &entry.path, 1, None, 2, 3, 1000)
            .unwrap());
        library.set_last_opened(root, &entry.path, 9000).unwrap();
        let config = Library::load_book_config(root, &entry.id).unwrap().unwrap();
        assert_eq!(
            (config.position_modified_ms, config.last_opened),
            (1000, 9000)
        );
        assert!(!library
            .apply_position_at(root, &entry.path, 9, None, 9, 9, 500)
            .unwrap());
        let config = Library::load_book_config(root, &entry.id).unwrap().unwrap();
        assert_eq!(config.last_chapter, 1);
        assert!(library
            .apply_position_at(root, &entry.path, 2, None, 3, 4, 2000)
            .unwrap());
        let config = Library::load_book_config(root, &entry.id).unwrap().unwrap();
        assert_eq!(
            (config.position_modified_ms, config.last_opened),
            (2000, 9000)
        );
        library
            .update_position(root, &entry.path, 2, None, 3, 4)
            .unwrap();
        assert_eq!(
            Library::load_book_config(root, &entry.id)
                .unwrap()
                .unwrap()
                .position_modified_ms,
            2000,
            "Reflowing the same locator cannot create a new edit"
        );
    }

    #[test]
    fn stale_reader_mutation_preserves_background_imports_and_cannot_resurrect_a_removed_book() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_str().unwrap();
        let mut writer = Library::default();
        let first = add_snapshot_book(&mut writer, root, "alpha");
        let mut stale = writer.clone();
        let second = add_snapshot_book(&mut writer, root, "beta");
        stale
            .update_position(root, &first.path, 2, None, 3, 4)
            .unwrap();
        let live = Library::load_from(root).unwrap();
        assert_eq!(live.books.len(), 2);
        assert!(live.books.iter().any(|entry| entry.id == second.id));
        assert_eq!(
            live.books
                .iter()
                .find(|entry| entry.id == first.id)
                .unwrap()
                .last_block,
            3
        );
        writer.remove_by_path(root, &first.path).unwrap();
        stale
            .update_position(root, &first.path, 9, None, 9, 9)
            .unwrap();
        let live = Library::load_from(root).unwrap();
        assert_eq!(live.books.len(), 1);
        assert_eq!(live.books[0].id, second.id);
        assert!(stale
            .rename_book(root, &first.id, "Do not resurrect")
            .is_err());
    }
    #[test]
    fn a_stale_display_index_removes_its_original_identity_after_another_snapshot_changes_membership(
    ) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_str().unwrap();
        let mut writer = Library::default();
        let first = add_snapshot_book(&mut writer, root, "alpha");
        let second = add_snapshot_book(&mut writer, root, "beta");
        let mut stale = writer.clone();
        writer.hide_by_path(root, &first.path).unwrap();
        let third = add_snapshot_book(&mut writer, root, "gamma");
        stale.remove(root, 1).unwrap();
        let live = Library::load_from(root).unwrap();
        assert_eq!(live.books.len(), 1);
        assert_eq!(live.books[0].id, third.id);
        assert!(std::path::Path::new(&third.path).exists());
        assert!(!std::path::Path::new(&second.path).exists());
    }
    #[test]
    fn two_concurrent_loaded_snapshots_import_without_losing_each_others_catalog_entries() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_string_lossy().into_owned();
        let mut initial = Library::default();
        add_snapshot_book(&mut initial, &root, "alpha");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let workers: Vec<_> = ["beta", "gamma"]
            .into_iter()
            .map(|name| {
                let mut snapshot = initial.clone();
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    add_snapshot_book(&mut snapshot, &root, name)
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let live = Library::load_from(&root).unwrap();
        assert_eq!(live.books.len(), 3);
    }

    #[test]
    fn update_position_round_trips_library_and_book_config() {
        let dir = test_dir("position_round_trip");
        let books = books_dir(dir.to_string_lossy().as_ref());
        std::fs::create_dir_all(&books).unwrap();
        let epub = books.join("00000000-0000-4000-8000-000000000001.epub");
        std::fs::write(&epub, b"placeholder").unwrap();
        let data_dir = dir.to_string_lossy().to_string();
        let path = epub.to_string_lossy().to_string();

        let mut library = Library::default();
        let entry = library
            .add_or_update(
                &data_dir,
                "Book".into(),
                path.clone(),
                2,
                Some("Chapter".into()),
            )
            .unwrap();
        library
            .update_position(&data_dir, &entry.path, 2, Some("Chapter".into()), 9, 3)
            .unwrap();

        let reloaded = Library::load_from(&data_dir).unwrap();
        assert_eq!(reloaded.books[0].last_block, 9);
        assert_eq!(reloaded.books[0].last_char_offset, 3);
        let config = Library::read_book_config(&data_dir, &entry.id).unwrap();
        assert_eq!(config.last_chapter, 2);
        assert_eq!(config.last_block, 9);
        assert_eq!(config.last_char_offset, 3);

        let _ = std::fs::remove_dir_all(dir);
    }
}
