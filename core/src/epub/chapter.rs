//! Data structures and logic related to EPUB chapters.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum InlineStyle {
    Normal,
    Bold,
    Italic,
    BoldItalic,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub enum CorrectionStatus {
    #[default]
    Pending,
    Accepted,
    Rejected,
    Ignored,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorrectionInfo {
    pub original: String,
    pub corrected: String,
    pub confidence: f32,
    /// Character offset within the block text (concatenated spans).
    #[serde(default)]
    pub char_offset: usize,
    pub status: CorrectionStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextSpan {
    pub text: String,
    pub style: InlineStyle,
    pub link_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<CorrectionInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ContentBlock {
    Heading {
        #[serde(default)]
        native_style: super::native::NativeStyle,
        level: u8,
        spans: Vec<TextSpan>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor_id: Option<String>,
    },
    Paragraph {
        #[serde(default)]
        native_style: super::native::NativeStyle,
        spans: Vec<TextSpan>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor_id: Option<String>,
    },
    Image {
        #[serde(default)]
        native_style: super::native::NativeStyle,
        data: Arc<Vec<u8>>,
        alt: Option<String>,
    },
    Separator,
    BlankLine,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chapter {
    #[serde(skip)]
    pub native_document: std::sync::Arc<super::native::NativeDocument>,
    pub title: String,
    pub blocks: Vec<ContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_href: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TocEntry {
    pub title: String,
    pub chapter_index: usize,
}

impl ContentBlock {
    /// Canonical reading coordinates count Unicode scalars across style runs.
    /// Images have no text offsets, even when an alternative label is present.
    pub fn text_runs(&self) -> impl Iterator<Item = &str> {
        let spans = match self {
            Self::Heading { spans, .. } | Self::Paragraph { spans, .. } => spans.as_slice(),
            _ => &[],
        };
        spans.iter().map(|span| span.text.as_str())
    }
    pub fn source_text(&self) -> String {
        self.text_runs().collect()
    }
    pub fn scalar_len(&self) -> usize {
        self.text_runs().map(|s| s.chars().count()).sum()
    }
    pub fn annotation_text(&self) -> String {
        match self {
            Self::Image { alt, .. } => alt.clone().unwrap_or_default(),
            _ => self.source_text(),
        }
    }

    pub fn native_style(&self) -> super::native::NativeStyle {
        match self {
            Self::Paragraph { native_style, .. }
            | Self::Heading { native_style, .. }
            | Self::Image { native_style, .. } => native_style.clone(),
            _ => Default::default(),
        }
    }
    pub fn set_native_style(&mut self, style: super::native::NativeStyle) {
        match self {
            Self::Paragraph { native_style, .. }
            | Self::Heading { native_style, .. }
            | Self::Image { native_style, .. } => *native_style = style,
            _ => {}
        }
    }
}
impl Chapter {
    /// A window that already displays the chapter title may omit this heading.
    /// Keep the original block indices, and never hide the only readable text.
    pub fn repeated_opening_heading(&self) -> Option<usize> {
        let mut text = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.text_runs().any(|run| !run.trim().is_empty()));
        let (index, heading @ ContentBlock::Heading { .. }) = text.next()? else {
            return None;
        };
        let compact = |c: &char| !c.is_whitespace();
        let repeats = heading
            .text_runs()
            .flat_map(str::chars)
            .filter(compact)
            .eq(self.title.chars().filter(compact));
        (repeats && text.next().is_some()).then_some(index)
    }

    pub fn apply_presentation(
        &mut self,
        policy: super::native::CssPolicy,
        scripts: bool,
        events: &[super::native::NativeEvent],
    ) -> Vec<String> {
        let result = self.native_document.present(policy, scripts, events);
        for (block, style) in self.blocks.iter_mut().zip(result.styles) {
            block.set_native_style(style);
        }
        result.errors
    }
}

/// A paragraph comment embedded in a review chapter. The timestamp is source
/// data; native views choose how to display it.
#[derive(Debug, Serialize)]
pub struct ReviewCard<'a> {
    pub content: &'a str,
    pub author: &'a str,
    pub timestamp: &'a str,
    pub likes: u32,
}

impl<'a> ReviewCard<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let (number, body) = text.trim().split_once('.')?;
        number.trim().parse::<u32>().ok()?;
        // Split only the trailing metadata. Both separators may occur in the comment.
        let mut parts = body.rsplitn(3, ['|', '｜']);
        let likes = parts
            .next()?
            .trim()
            .strip_prefix("赞")?
            .strip_prefix([':', '：'])?
            .trim()
            .parse()
            .ok()?;
        let timestamp = parts
            .next()?
            .trim()
            .strip_prefix("时间")?
            .strip_prefix([':', '：'])?
            .trim();
        let body = parts.next()?;
        let pos = ["作者：", "作者:"]
            .iter()
            .filter_map(|marker| body.rfind(marker))
            .max()?;
        let (content, byline) = body.split_at(pos);
        let author = byline
            .strip_prefix("作者")?
            .strip_prefix([':', '：'])?
            .trim();
        Some(Self {
            content: content.trim(),
            author,
            timestamp,
            likes,
        })
    }
}
#[cfg(test)]
mod review_tests {
    use super::ReviewCard;
    #[test]
    fn comment_delimiters_do_not_consume_the_byline() {
        let card =
            ReviewCard::parse("12. 【作者：甲 | 乙｜丙】 作者:小明 ｜ 时间：1234|赞:52").unwrap();
        assert_eq!(card.content, "【作者：甲 | 乙｜丙】");
        assert_eq!(
            (card.author, card.timestamp, card.likes),
            ("小明", "1234", 52)
        );
        assert!(ReviewCard::parse("12. 普通段落 | 时间：1234 | 赞：52").is_none());
        assert!(ReviewCard::parse("1. 原文 作者:小明 | 时间:0 | 赞:错误").is_none());
    }
}
