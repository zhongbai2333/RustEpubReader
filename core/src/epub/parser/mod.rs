//! EPUB parser module containing sub-parsers for HTML, images, and other aspects.
mod html;
mod image;
mod lazy;
pub(crate) use lazy::read_bounded;
pub use lazy::{ChapterStore, LoadedChapter};

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rbook::ebook::resource::ResourceKey;
use rbook::epub::Epub as RbookEpub;

use super::{Chapter, TocEntry};
use image::load_referenced_images;

/// Render blocks grouped by chapter, with shared block and scalar coordinates.
pub type RenderChapters = Vec<Vec<(usize, usize, super::ContentBlock)>>;

/// Render-only illustrations attached to stable canonical block coordinates.
#[derive(Clone, Debug)]
pub struct SupplementalImage {
    pub block: usize,
    pub after: bool,
    pub data: std::sync::Arc<Vec<u8>>,
    pub alt: Option<String>,
}

fn resource_key_to_string(key: &ResourceKey<'_>) -> Option<String> {
    match key {
        ResourceKey::Value(value) => Some(value.as_ref().to_string()),
        ResourceKey::Position(_) => None,
    }
}

fn resource_path(path: &str) -> String {
    path.split(['#', '?'])
        .next()
        .unwrap_or(path)
        .replace('\\', "/")
}

fn normalize_resource_path(path: &str) -> String {
    collapse_path_segments(&resource_path(path))
}

fn collapse_path_segments(clean: &str) -> String {
    let absolute = clean.starts_with('/');
    let mut parts = Vec::new();
    for part in clean.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Prefer an exact spine path. A basename fallback is safe only when it
/// identifies one resource. Repeated fragment links use the first title.
#[derive(Default)]
struct TocIndex {
    exact: HashMap<String, usize>,
    by_name: HashMap<String, Option<usize>>,
}
impl TocIndex {
    fn new(items: &[(String, String)]) -> Self {
        let mut index = Self::default();
        for (i, (_, path)) in items.iter().enumerate() {
            let path = path.trim_start_matches('/');
            if path.is_empty() || index.exact.contains_key(path) {
                continue;
            }
            index.exact.insert(path.to_owned(), i);
            let name = path.rsplit('/').next().unwrap_or(path);
            index
                .by_name
                .entry(name.to_owned())
                .and_modify(|item| *item = None)
                .or_insert(Some(i));
        }
        index
    }
    fn find(&self, path: &str) -> Option<usize> {
        let normalized = normalize_resource_path(path);
        let path = normalized.trim_start_matches('/');
        self.exact.get(path).copied().or_else(|| {
            self.by_name
                .get(path.rsplit('/').next()?)
                .copied()
                .flatten()
        })
    }
}

/// Link the nth review of a title to its nth chapter, even if the review
/// appears earlier in the spine. Avoid rescanning the book for each review.
fn review_catalogue(chapters: &[Chapter]) -> (HashMap<usize, usize>, HashSet<usize>) {
    let mut by_title = HashMap::<&str, std::collections::VecDeque<usize>>::new();
    let mut indices = HashSet::new();
    for (index, chapter) in chapters.iter().enumerate() {
        if let Some(base) = chapter.title.strip_suffix(" - 段评") {
            by_title.entry(base).or_default().push_back(index);
            indices.insert(index);
        }
    }
    let mut links = HashMap::new();
    if !by_title.is_empty() {
        for (index, chapter) in chapters.iter().enumerate() {
            if let Some(review) = by_title
                .get_mut(chapter.title.as_str())
                .and_then(|queue| queue.pop_front())
            {
                links.insert(index, review);
            }
        }
    }
    (links, indices)
}

fn collect_toc_items(epub: &RbookEpub) -> Vec<(String, String)> {
    let mut items = Vec::new();
    if let Some(root) = epub.toc().contents() {
        for entry in root.flatten() {
            let Some(manifest_entry) = entry.manifest_entry() else {
                continue;
            };
            let Some(path) = resource_key_to_string(manifest_entry.resource().key()) else {
                continue;
            };
            items.push((entry.label().to_string(), normalize_resource_path(&path)));
        }
    }
    items
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EpubBook {
    #[serde(skip)]
    pub chapter_store: Option<std::sync::Arc<ChapterStore>>,
    pub title: String,
    pub chapters: Vec<Chapter>,
    pub toc: Vec<TocEntry>,
    #[serde(skip)]
    pub cover_data: Option<Vec<u8>>,
    #[serde(skip)]
    pub fonts: Vec<(String, Vec<u8>)>,
    #[serde(skip)]
    pub supplemental_images: HashMap<usize, Vec<SupplementalImage>>,
    #[serde(default)]
    pub chapter_reviews: HashMap<usize, usize>,
    #[serde(default)]
    pub review_chapter_indices: HashSet<usize>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct EpubMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rights: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contributor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter_count: Option<usize>,
}

impl EpubBook {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let epub = std::sync::Arc::new(
            RbookEpub::open(path).map_err(|e| format!("无法打开 EPUB 文件: {e}"))?,
        );
        let metadata = epub.metadata();

        let title = metadata
            .title()
            .map(|item| item.value().to_string())
            .unwrap_or_else(|| "未知书名".to_string());

        let cover_data = epub
            .manifest()
            .cover_image()
            .and_then(|entry| entry.read_bytes().ok());

        let mut chapters = Vec::new();
        let mut toc = Vec::new();
        let mut supplemental_images = HashMap::new();
        let mut pending_images = Vec::new();

        // Build image resource path index (lazy: bytes loaded only when referenced)
        let image_resource_paths: Vec<String> = epub
            .manifest()
            .images()
            .filter_map(|entry| resource_key_to_string(entry.resource().key()))
            .collect();
        let mut image_resources: HashMap<String, Vec<u8>> = HashMap::new();

        let toc_items = collect_toc_items(&epub);
        let toc_index = TocIndex::new(&toc_items);
        let native_resources =
            std::sync::Arc::new(super::native::NativeResources::new(epub.clone()));

        for spine_entry in epub.spine().iter() {
            let Some(manifest_entry) = spine_entry.manifest_entry() else {
                continue;
            };
            let kind = manifest_entry.kind().as_str().to_string();
            if !kind.starts_with("application/xhtml") && !kind.starts_with("text/html") {
                continue;
            }

            let Some(raw_path) = resource_key_to_string(manifest_entry.resource().key()) else {
                continue;
            };
            let path_str = normalize_resource_path(&raw_path);
            let html = manifest_entry
                .read_str()
                .map_err(|e| format!("无法读取资源: {path_str}: {e}"))?;

            let document = scraper::Html::parse_document(&html);
            // Reuse this DOM for media, canonical blocks and native style bindings.
            load_referenced_images(
                &document,
                &path_str,
                &image_resource_paths,
                &mut image_resources,
                |resolved| epub.read_resource_bytes(resolved).ok(),
            );

            let canonical =
                html::parse_document_blocks(&document, &path_str, &image_resources, false);
            let chapter_media = html::supplemental_document_images(
                &document,
                &path_str,
                &image_resources,
                &canonical,
            );
            let blocks: Vec<_> = canonical.into_iter().map(|(_, _, block)| block).collect();

            let toc_match = toc_index.find(&path_str);
            let chapter_title = toc_match
                .map(|index| toc_items[index].0.clone())
                .unwrap_or_else(|| format!("第 {} 章", chapters.len() + 1));

            if blocks.is_empty() {
                // Previously omitted image-only spine items must not renumber
                // saved text chapters. Display their media beside the next
                // canonical chapter while retaining the original shared indices.
                pending_images.extend(chapter_media.into_iter().map(|mut image| {
                    image.block = 0;
                    image.after = false;
                    image
                }));
                continue;
            }

            let chapter_idx = chapters.len();

            let mut media = std::mem::take(&mut pending_images);
            media.extend(chapter_media);
            if !media.is_empty() {
                supplemental_images.insert(chapter_idx, media);
            }

            let native_document = super::native::NativeDocument::deferred(
                html,
                path_str.clone(),
                &blocks,
                native_resources.clone(),
            );
            chapters.push(Chapter {
                native_document: std::sync::Arc::new(native_document),
                title: chapter_title.clone(),
                blocks,
                source_href: Some(path_str.clone()),
            });

            if toc_match.is_some() {
                toc.push(TocEntry {
                    title: chapter_title,
                    chapter_index: chapter_idx,
                });
            }
        }

        if !pending_images.is_empty() {
            if let Some(chapter) = chapters.last() {
                let block = chapter.blocks.len().saturating_sub(1);
                for image in &mut pending_images {
                    image.block = block;
                    image.after = true;
                }
                supplemental_images
                    .entry(chapters.len() - 1)
                    .or_default()
                    .extend(pending_images);
            } else {
                // A wholly illustrated book had no readable coordinates before.
                // Give each image its own canonical block so it can paginate.
                chapters.push(Chapter {
                    native_document: Default::default(),
                    title: title.clone(),
                    source_href: None,
                    blocks: pending_images
                        .into_iter()
                        .map(|image| super::ContentBlock::Image {
                            native_style: Default::default(),
                            data: image.data,
                            alt: image.alt,
                        })
                        .collect(),
                });
            }
        }

        if toc.is_empty() {
            toc = chapters
                .iter()
                .enumerate()
                .map(|(i, ch)| TocEntry {
                    title: ch.title.clone(),
                    chapter_index: i,
                })
                .collect();
        }

        let mut fonts = Vec::new();
        for entry in epub.manifest().fonts() {
            if let Ok(data) = entry.read_bytes() {
                let name = resource_key_to_string(entry.resource().key())
                    .and_then(|path| {
                        Path::new(&path)
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                    })
                    .unwrap_or_else(|| "EmbeddedFont".to_string());
                fonts.push((name, data));
            }
        }

        let (chapter_reviews, review_chapter_indices) = review_catalogue(&chapters);

        Ok(EpubBook {
            chapter_store: None,
            title,
            chapters,
            toc,
            cover_data,
            fonts,
            supplemental_images,
            chapter_reviews,
            review_chapter_indices,
        })
    }

    /// Render-only supplemental media; tuple indices retain the original shared
    /// block/scalar coordinate. The canonical chapters and sync schema stay stable.
    pub fn render_chapter(
        &self,
        index: usize,
    ) -> Result<Vec<(usize, usize, super::ContentBlock)>, String> {
        let loaded = self.loaded_chapter(index)?;
        let chapter = &loaded.chapter;
        let media = loaded.images.as_slice();
        let mut blocks = Vec::new();
        for (i, block) in chapter.blocks.iter().enumerate() {
            for image in media
                .iter()
                .filter(|image| image.block == i && !image.after)
            {
                blocks.push((
                    i,
                    0,
                    super::ContentBlock::Image {
                        native_style: Default::default(),
                        data: image.data.clone(),
                        alt: image.alt.clone(),
                    },
                ));
            }
            blocks.push((i, 0, block.clone()));
            let end = block.scalar_len();
            for image in media.iter().filter(|image| image.block == i && image.after) {
                blocks.push((
                    i,
                    end,
                    super::ContentBlock::Image {
                        native_style: Default::default(),
                        data: image.data.clone(),
                        alt: image.alt.clone(),
                    },
                ));
            }
        }
        Ok(blocks)
    }
    pub fn render_blocks<P: AsRef<Path>>(&self, _path: P) -> Result<RenderChapters, String> {
        (0..self.chapters.len())
            .map(|index| self.render_chapter(index))
            .collect()
    }

    /// Rebind lazy resources after importing an identical, hash-verified copy.
    /// Canonical chapter bodies and saved coordinates are not rebuilt.
    pub fn relocate_source(&self, path: &Path) -> Result<(), String> {
        if let Some(store) = &self.chapter_store {
            return store.relocate(path);
        }
        for chapter in &self.chapters {
            if chapter.native_document.relocate_source(path)? {
                break;
            }
        }
        Ok(())
    }

    /// Compute SHA-256 hash of an epub file for cross-device identification
    pub fn file_hash(path: &str) -> Result<String, String> {
        crate::file_hash(path)
    }

    /// Read the manifest cover without reading chapter HTML, CSS, images or fonts.
    pub fn read_cover<P: AsRef<Path>>(path: P) -> Result<Option<Vec<u8>>, String> {
        let epub = RbookEpub::options()
            .skip_toc(true)
            .skip_spine(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        epub.manifest()
            .cover_image()
            .map(|entry| {
                // Stop ZIP decompression before an oversized cover can allocate
                // an unbounded buffer. No chapter/resource cache is involved.
                struct CoverBytes(Vec<u8>);
                impl std::io::Write for CoverBytes {
                    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                        if bytes.len() > (16 * 1024 * 1024_usize).saturating_sub(self.0.len()) {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "Cover exceeds shelf image limit",
                            ));
                        }
                        self.0.extend_from_slice(bytes);
                        Ok(bytes.len())
                    }
                    fn flush(&mut self) -> std::io::Result<()> {
                        Ok(())
                    }
                }
                let mut bytes = CoverBytes(Vec::new());
                entry.copy_bytes(&mut bytes).map_err(|e| e.to_string())?;
                Ok(bytes.0)
            })
            .transpose()
    }

    /// Read only the title metadata from an epub file without full parsing.
    pub fn read_title<P: AsRef<Path>>(path: P) -> Option<String> {
        let epub = RbookEpub::options()
            .skip_toc(true)
            .skip_manifest(true)
            .skip_spine(true)
            .open(path)
            .ok()?;
        epub.metadata().title().map(|item| item.value().to_string())
    }

    /// Read all available Dublin Core metadata from an epub file without full parsing.
    pub fn read_metadata<P: AsRef<Path>>(path: P) -> Option<EpubMetadata> {
        let epub = RbookEpub::options()
            .skip_toc(true)
            .skip_manifest(true)
            .skip_spine(true)
            .open(path)
            .ok()?;
        let metadata = epub.metadata();
        let title = metadata.title().map(|item| item.value().to_string());
        let author = metadata
            .creators()
            .next()
            .map(|item| item.value().to_string());
        let publisher = metadata
            .publishers()
            .next()
            .map(|item| item.value().to_string());
        let identifier = metadata.identifier().map(|item| item.value().to_string());
        let description = metadata.description().map(|item| item.value().to_string());
        let contributor = metadata
            .contributors()
            .next()
            .map(|item| item.value().to_string());
        let chapter_count = Some(epub.spine().len());

        Some(EpubMetadata {
            title,
            author,
            publisher,
            language: None,
            identifier,
            description,
            subject: None,
            date: None,
            rights: None,
            contributor,
            chapter_count,
        })
    }
}

impl EpubBook {
    /// Resolve only book-local navigation, relative to the clicked chapter.
    pub fn native_link(
        &self,
        chapter: usize,
        href: &str,
    ) -> Option<super::native::NativeLinkTarget> {
        let href = href.trim();
        if href.len() > 8192 || href.chars().any(char::is_control) {
            return None;
        }
        let (path, fragment) = href
            .split_once('#')
            .map_or((href, None), |(p, id)| (p, Some(id)));
        let path = decode_fragment(path.split('?').next()?)?;
        let current = self.chapters.get(chapter)?;
        let target = if path.is_empty() {
            chapter
        } else {
            let resolved = super::native::resolve(current.source_href.as_deref()?, &path)?;
            self.chapters.iter().position(|c| {
                c.source_href.as_deref().is_some_and(|p| {
                    normalize_resource_path(p) == normalize_resource_path(&resolved)
                })
            })?
        };
        let (block, char_offset) = match fragment.filter(|id| !id.is_empty()) {
            Some(id) => self
                .chapter(target)
                .ok()?
                .native_document
                .anchor(&decode_fragment(id)?)?,
            None => (0, 0),
        };
        Some(super::native::NativeLinkTarget {
            chapter: target,
            block,
            char_offset,
        })
    }

    pub fn native_note(&self, chapter: usize, href: &str) -> Option<super::native::NativeNote> {
        let (path, id) = href.split_once('#')?;
        if id.is_empty() {
            return None;
        }
        let source = self.chapters.get(chapter)?.source_href.as_deref()?;
        let target = if path.is_empty() {
            chapter
        } else {
            let resolved = super::native::resolve(source, path)?;
            self.chapters.iter().position(|c| {
                c.source_href.as_deref().is_some_and(|p| {
                    normalize_resource_path(p) == normalize_resource_path(&resolved)
                })
            })?
        };
        let id = decode_fragment(id)?;
        self.chapter(target)
            .ok()?
            .native_document
            .note(&id)
            .map(|text| super::native::NativeNote {
                text,
                href: href.into(),
            })
    }
}
fn decode_fragment(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut output = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            output.push(
                u8::from_str_radix(std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?, 16)
                    .ok()?,
            );
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_chapter_names_keep_their_own_reviews() {
        let chapters = ["A - 段评", "A", "A", "A - 段评", "B - 段评"].map(|title| Chapter {
            title: title.into(),
            blocks: Vec::new(),
            source_href: None,
            native_document: Default::default(),
        });
        let (links, reviews) = review_catalogue(&chapters);
        assert_eq!(links, HashMap::from([(1, 0), (2, 3)]));
        assert_eq!(reviews, HashSet::from([0, 3, 4]));
    }
    #[test]
    fn toc_prefers_exact_paths_and_never_labels_unrelated_chapters_by_suffix() {
        let items = [
            "a/ch.xhtml",
            "b/ch.xhtml",
            "b/ch.xhtml",
            "2.xhtml",
            "中文.xhtml",
            "",
        ]
        .map(|path| (String::new(), path.to_owned()));
        let index = TocIndex::new(&items);
        assert_eq!(index.find("/a/../b/ch.xhtml#note"), Some(1));
        assert_eq!(index.find("a\\ch.xhtml?q=1"), Some(0));
        assert_eq!(index.find("other/中文.xhtml"), Some(4));
        assert_eq!(index.find("other/ch.xhtml"), None);
        assert_eq!(index.find("chapter12.xhtml"), None);
        assert_eq!(index.find(""), None);
    }
}
