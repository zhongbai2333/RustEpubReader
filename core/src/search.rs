//! Book content and library metadata search engine.
use crate::epub::EpubBook;
use regex::{Regex, RegexBuilder};

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub chapter_index: usize,
    pub chapter_title: String,
    pub block_index: usize,
    pub context: String,
    /// Unicode scalar offset from the start of the original block, for navigation.
    pub char_offset: usize,
    /// UTF-8 byte range in the original block, retained for bridge compatibility.
    pub match_start: usize,
    pub match_len: usize,
}

/// Search the full text of an EPUB book for a query string.
pub fn search_book(book: &EpubBook, query: &str, case_sensitive: bool) -> Vec<SearchResult> {
    search_book_checked(book, query, case_sensitive, || false).unwrap_or_default()
}

/// Sequential, bounded search. A failed chapter must not look like an empty match set.
pub fn search_book_checked(
    book: &EpubBook,
    query: &str,
    case_sensitive: bool,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<SearchResult>, String> {
    let mut results = Vec::new();
    if query.is_empty() {
        return Ok(results);
    }

    let pattern = literal_pattern(query, case_sensitive)?;

    for ch_idx in 0..book.chapters.len() {
        if cancelled() {
            return Err("Search cancelled".into());
        }
        let chapter = book.chapter(ch_idx)?;
        for (blk_idx, block) in chapter.blocks.iter().enumerate() {
            if cancelled() {
                return Err("Search cancelled".into());
            }
            let text = block.source_text();
            for result in block_matches(&text, &pattern, ch_idx, &chapter.title, blk_idx) {
                results.push(result);
                if results.len() >= 1000 {
                    return Ok(results);
                }
            }
        }
    }
    Ok(results)
}

// Match on the source itself. Lowercasing a query or block can change its
// UTF-8 length and invalidate both slice boundaries and reading coordinates.
fn literal_pattern(query: &str, case_sensitive: bool) -> Result<Regex, String> {
    RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|error| error.to_string())
}

fn block_matches<'a>(
    text: &'a str,
    pattern: &'a Regex,
    chapter_index: usize,
    title: &'a str,
    block_index: usize,
) -> impl Iterator<Item = SearchResult> + 'a {
    let mut previous = 0;
    let mut char_offset = 0;
    pattern.find_iter(text).map(move |hit| {
        // Count each scalar once even in a long paragraph with many matches.
        char_offset += text[previous..hit.start()].chars().count();
        previous = hit.start();
        let left = text[..hit.start()]
            .char_indices()
            .rev()
            .nth(19)
            .map_or(0, |(index, _)| index);
        let right = text[hit.end()..]
            .char_indices()
            .nth(20)
            .map_or(text.len(), |(index, _)| hit.end() + index);
        SearchResult {
            chapter_index,
            chapter_title: title.to_owned(),
            block_index,
            context: text[left..right].to_owned(),
            char_offset,
            match_start: hit.start(),
            match_len: hit.len(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_folding_preserves_original_byte_and_scalar_positions() {
        let text = "📚前K中文K";
        let pattern = literal_pattern("K", false).unwrap();
        let hits: Vec<_> = block_matches(text, &pattern, 1, "title", 2).collect();
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].char_offset, hits[1].char_offset), (2, 5));
        assert_eq!((hits[0].match_len, hits[1].match_len), (3, 1));
        for hit in hits {
            assert!(text
                .get(hit.match_start..hit.match_start + hit.match_len)
                .is_some());
            assert_eq!(hit.context, text);
        }
    }

    #[test]
    fn queries_are_literal_and_context_is_bounded_by_scalars() {
        let text = format!("{}[A]. [a].{}", "前".repeat(30), "后".repeat(30));
        let pattern = literal_pattern("[A].", true).unwrap();
        let hits: Vec<_> = block_matches(&text, &pattern, 0, "", 0).collect();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].context.chars().count(), 44);
        assert_eq!(hits[0].char_offset, 30);
    }
}
