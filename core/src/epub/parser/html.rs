//! Contains HTML and XHTML parsing logic for EPUB content.
use std::collections::{HashMap, HashSet};

use scraper::{ElementRef, Html, Selector};

use super::image::{image_src, native_image_bytes, resolve_image_data};
use crate::epub::{ContentBlock, InlineStyle, TextSpan};

#[cfg(test)]
pub(super) fn parse_html_blocks(
    html: &str,
    chapter_path: &str,
    image_resources: &HashMap<String, Vec<u8>>,
) -> Vec<ContentBlock> {
    parse_blocks(html, chapter_path, image_resources, false)
        .into_iter()
        .map(|(_, _, block)| block)
        .collect()
}

/// Supplement media for rendering without renumbering persisted content blocks.
/// Images inside a paragraph are displayed before its original text; the shared
/// anchor still refers to that original text block (or the preceding block's end).
#[cfg(test)]
pub(super) fn parse_render_blocks(
    html: &str,
    chapter_path: &str,
    image_resources: &HashMap<String, Vec<u8>>,
) -> Vec<(usize, usize, ContentBlock)> {
    parse_blocks(html, chapter_path, image_resources, true)
}

pub(super) fn supplemental_document_images(
    document: &Html,
    chapter_path: &str,
    resources: &HashMap<String, Vec<u8>>,
    canonical: &[(usize, usize, ContentBlock)],
) -> Vec<super::SupplementalImage> {
    // Text-only chapters need no second traversal or duplicate text allocation.
    if document
        .select(&Selector::parse("img, image, svg").unwrap())
        .next()
        .is_none()
    {
        return Vec::new();
    }
    let mut next_block = 0;
    parse_document_blocks(document, chapter_path, resources, true)
        .into_iter()
        .filter_map(|(block, _, rendered)| {
            // Canonical images occur once in both streams. All other images
            // are supplemental and must not shift text/highlight coordinates.
            if let ContentBlock::Image { data, alt, .. } = rendered {
                if block == next_block
                    && matches!(canonical.get(block).map(|(_,_,b)| b), Some(ContentBlock::Image { data: original, alt: original_alt, .. }) if original == &data && original_alt == &alt)
                {
                    next_block += 1;
                    None
                } else {
                    Some(super::SupplementalImage { block, after: next_block >= canonical.len(), data, alt })
                }
            } else {
                next_block += 1;
                None
            }
        })
        .collect()
}
#[cfg(test)]
fn parse_blocks(
    html: &str,
    chapter_path: &str,
    image_resources: &HashMap<String, Vec<u8>>,
    render: bool,
) -> Vec<(usize, usize, ContentBlock)> {
    parse_document_blocks(
        &Html::parse_document(html),
        chapter_path,
        image_resources,
        render,
    )
}
pub(super) fn parse_document_blocks(
    document: &Html,
    chapter_path: &str,
    image_resources: &HashMap<String, Vec<u8>>,
    render: bool,
) -> Vec<(usize, usize, ContentBlock)> {
    let body_sel = Selector::parse("body").expect("valid selector");
    let start_elem = document
        .select(&body_sel)
        .next()
        .unwrap_or_else(|| document.root_element());
    let mut blocks = Vec::new();
    let mut media = Vec::new();
    collect_blocks(
        start_elem,
        &mut blocks,
        chapter_path,
        image_resources,
        render,
        &mut media,
    );
    let mut media: HashSet<usize> = media.into_iter().collect();
    // Leading/trailing canonical blank lines stay absent from shared coordinates,
    // even when a supplemental image appears before/after them in the render list.
    let first = (0..blocks.len())
        .find(|i| !media.contains(i) && !matches!(blocks[*i], ContentBlock::BlankLine));
    let last = (0..blocks.len())
        .rev()
        .find(|i| !media.contains(i) && !matches!(blocks[*i], ContentBlock::BlankLine));
    for (i, block) in blocks.iter().enumerate() {
        if matches!(block, ContentBlock::BlankLine)
            && (first.is_none_or(|first| i < first) || last.is_none_or(|last| i > last))
        {
            media.insert(i);
        }
    }
    let leading = blocks
        .iter()
        .take_while(|b| matches!(b, ContentBlock::BlankLine))
        .count();
    let end = (blocks.len()
        - blocks
            .iter()
            .rev()
            .take_while(|b| matches!(b, ContentBlock::BlankLine))
            .count())
    .max(leading);
    let source_count = (leading..end).filter(|i| !media.contains(i)).count();
    let last_offset = (leading..end)
        .rev()
        .find(|i| !media.contains(i))
        .map(|i| blocks[i].scalar_len())
        .unwrap_or(0);
    let mut source = 0;
    blocks
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i >= leading && *i < end)
        .map(|(index, block)| {
            let extra = media.contains(&index);
            let result = (
                source.min(source_count.saturating_sub(1)),
                if source >= source_count {
                    last_offset
                } else {
                    0
                },
                block,
            );
            if !extra {
                source += 1;
            }
            result
        })
        .collect()
}
fn supplement_images(
    parent: ElementRef,
    blocks: &mut Vec<ContentBlock>,
    chapter_path: &str,
    resources: &HashMap<String, Vec<u8>>,
    media: &mut Vec<usize>,
    mut text: Option<ContentBlock>,
) {
    // Keep each canonical paragraph intact, including its bookmark offsets.
    // Emit its text at the first visible text node so trailing pictures stay
    // behind it and leading pictures keep their document order.
    for child in parent.descendants() {
        if text.is_some()
            && matches!(child.value(), scraper::Node::Text(t) if !t.trim().is_empty())
            && !child
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|a| matches!(a.value().name(), "script" | "style" | "svg"))
        {
            blocks.extend(text.take());
        }
        let Some(image) = ElementRef::wrap(child) else {
            continue;
        };
        if !matches!(image.value().name(), "img" | "image" | "svg") {
            continue;
        }
        let node = image.value();
        if node.name() == "svg" {
            if image
                .select(&Selector::parse("image").expect("valid selector"))
                .next()
                .is_none()
                && !image
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .any(|ancestor| ancestor.value().name() == "svg")
            {
                media.push(blocks.len());
                blocks.push(ContentBlock::Image {
                    native_style: Default::default(),
                    data: std::sync::Arc::new(native_image_bytes(image.html().into_bytes())),
                    alt: None,
                });
            }
            continue;
        }
        let src = image_src(node);
        if let Some(data) = resolve_image_data(src, chapter_path, resources) {
            media.push(blocks.len());
            blocks.push(ContentBlock::Image {
                native_style: Default::default(),
                data,
                alt: node.attr("alt").map(str::to_owned),
            });
        }
    }
    blocks.extend(text);
}

fn collect_blocks(
    parent: ElementRef,
    blocks: &mut Vec<ContentBlock>,
    chapter_path: &str,
    image_resources: &HashMap<String, Vec<u8>>,
    render: bool,
    media: &mut Vec<usize>,
) {
    for child in parent.children() {
        match child.value() {
            scraper::Node::Element(elem) => {
                let tag: &str = &elem.name.local;
                if let Some(elem_ref) = ElementRef::wrap(child) {
                    match tag {
                        "p" | "figcaption" | "cite" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            let heading = tag.starts_with('h');
                            let style = if heading {
                                InlineStyle::Bold
                            } else {
                                InlineStyle::Normal
                            };
                            let spans = collect_spans(elem_ref, style, None);
                            let anchor_id = elem.attr("id").map(str::to_owned);
                            let text =
                                (has_visible_text(&spans) || anchor_id.is_some()).then(|| {
                                    if heading {
                                        ContentBlock::Heading {
                                            native_style: Default::default(),
                                            level: tag.as_bytes()[1] - b'0',
                                            spans,
                                            anchor_id,
                                        }
                                    } else {
                                        ContentBlock::Paragraph {
                                            native_style: Default::default(),
                                            spans,
                                            anchor_id,
                                        }
                                    }
                                });
                            if render {
                                supplement_images(
                                    elem_ref,
                                    blocks,
                                    chapter_path,
                                    image_resources,
                                    media,
                                    text,
                                );
                            } else {
                                blocks.extend(text);
                            }
                        }
                        "hr" => blocks.push(ContentBlock::Separator),
                        "br" => blocks.push(ContentBlock::BlankLine),
                        "div" | "section" | "article" | "main" | "body" | "html" | "nav"
                        | "header" | "footer" | "aside" => {
                            collect_blocks(
                                elem_ref,
                                blocks,
                                chapter_path,
                                image_resources,
                                render,
                                media,
                            );
                        }
                        "ul" | "ol" => {
                            if render {
                                supplement_images(
                                    elem_ref,
                                    blocks,
                                    chapter_path,
                                    image_resources,
                                    media,
                                    None,
                                );
                            }
                            collect_list(elem_ref, blocks, tag == "ol");
                        }
                        "blockquote" => {
                            let mut inner = Vec::new();
                            let mut nested_media = Vec::new();
                            collect_blocks(
                                elem_ref,
                                &mut inner,
                                chapter_path,
                                image_resources,
                                render,
                                &mut nested_media,
                            );
                            media.extend(nested_media.iter().map(|i| blocks.len() + i));
                            for block in inner {
                                if let ContentBlock::Paragraph {
                                    mut spans,
                                    anchor_id,
                                    native_style,
                                } = block
                                {
                                    spans.insert(
                                        0,
                                        TextSpan {
                                            text: "\u{2502} ".to_string(),
                                            style: InlineStyle::Normal,
                                            link_url: None,
                                            correction: None,
                                        },
                                    );
                                    blocks.push(ContentBlock::Paragraph {
                                        spans,
                                        anchor_id,
                                        native_style,
                                    });
                                } else {
                                    blocks.push(block);
                                }
                            }
                        }
                        "pre" | "code" => {
                            let text = elem_ref.text().collect::<String>();
                            if !text.trim().is_empty() {
                                blocks.push(ContentBlock::Paragraph {
                                    native_style: Default::default(),
                                    spans: vec![TextSpan {
                                        text,
                                        style: InlineStyle::Normal,
                                        link_url: None,
                                        correction: None,
                                    }],
                                    anchor_id: None,
                                });
                            }
                        }
                        "table" => {
                            if render {
                                supplement_images(
                                    elem_ref,
                                    blocks,
                                    chapter_path,
                                    image_resources,
                                    media,
                                    None,
                                );
                            }
                            collect_table(elem_ref, blocks);
                        }
                        "script" | "style" | "meta" | "link" | "title" | "head" => {}
                        "img" | "image" => {
                            let src = image_src(elem);
                            if let Some(data) =
                                resolve_image_data(src, chapter_path, image_resources)
                            {
                                let alt = elem.attr("alt").map(|s| s.to_string());
                                blocks.push(ContentBlock::Image {
                                    data,
                                    alt,
                                    native_style: Default::default(),
                                });
                            }
                        }
                        "svg" => {
                            let image_sel = Selector::parse("image").expect("valid selector");
                            if render && elem_ref.select(&image_sel).next().is_none() {
                                media.push(blocks.len());
                                blocks.push(ContentBlock::Image {
                                    native_style: Default::default(),
                                    data: std::sync::Arc::new(native_image_bytes(
                                        elem_ref.html().into_bytes(),
                                    )),
                                    alt: None,
                                });
                            }
                            for img_node in elem_ref.select(&image_sel) {
                                let src = image_src(img_node.value());
                                if let Some(data) =
                                    resolve_image_data(src, chapter_path, image_resources)
                                {
                                    let alt = img_node.value().attr("alt").map(|s| s.to_string());
                                    blocks.push(ContentBlock::Image {
                                        data,
                                        alt,
                                        native_style: Default::default(),
                                    });
                                }
                            }
                        }
                        _ => {
                            let has_block_children = elem_ref.children().any(|c| {
                                if let scraper::Node::Element(e) = c.value() {
                                    let t: &str = &e.name.local;
                                    matches!(
                                        t,
                                        "p" | "div"
                                            | "h1"
                                            | "h2"
                                            | "h3"
                                            | "h4"
                                            | "h5"
                                            | "h6"
                                            | "ul"
                                            | "ol"
                                            | "blockquote"
                                            | "section"
                                            | "article"
                                            | "table"
                                    )
                                } else {
                                    false
                                }
                            });
                            if has_block_children {
                                collect_blocks(
                                    elem_ref,
                                    blocks,
                                    chapter_path,
                                    image_resources,
                                    render,
                                    media,
                                );
                            } else {
                                let spans = collect_spans(elem_ref, InlineStyle::Normal, None);
                                let text =
                                    has_visible_text(&spans).then_some(ContentBlock::Paragraph {
                                        native_style: Default::default(),
                                        spans,
                                        anchor_id: None,
                                    });
                                if render {
                                    supplement_images(
                                        elem_ref,
                                        blocks,
                                        chapter_path,
                                        image_resources,
                                        media,
                                        text,
                                    );
                                } else {
                                    blocks.extend(text);
                                }
                            }
                        }
                    }
                }
            }
            scraper::Node::Text(text) => {
                let s = text.trim();
                if !s.is_empty() {
                    blocks.push(ContentBlock::Paragraph {
                        native_style: Default::default(),
                        spans: vec![TextSpan {
                            text: s.to_string(),
                            style: InlineStyle::Normal,
                            link_url: None,
                            correction: None,
                        }],
                        anchor_id: None,
                    });
                }
            }
            _ => {}
        }
    }
}

fn collect_spans(
    parent: ElementRef,
    inherited_style: InlineStyle,
    link_url: Option<&str>,
) -> Vec<TextSpan> {
    let mut spans = Vec::new();
    for child in parent.children() {
        match child.value() {
            scraper::Node::Text(text) => {
                let s = normalize_whitespace(text);
                if !s.is_empty() {
                    spans.push(TextSpan {
                        text: s,
                        style: inherited_style.clone(),
                        link_url: link_url.map(|u| u.to_string()),
                        correction: None,
                    });
                }
            }
            scraper::Node::Element(elem) => {
                if let Some(elem_ref) = ElementRef::wrap(child) {
                    let tag: &str = &elem.name.local;
                    if tag == "br" {
                        spans.push(TextSpan {
                            text: "\n".to_string(),
                            style: InlineStyle::Normal,
                            link_url: None,
                            correction: None,
                        });
                        continue;
                    }
                    if matches!(tag, "script" | "style") {
                        continue;
                    }
                    let new_style = match tag {
                        "b" | "strong" => match &inherited_style {
                            InlineStyle::Italic | InlineStyle::BoldItalic => {
                                InlineStyle::BoldItalic
                            }
                            _ => InlineStyle::Bold,
                        },
                        "i" | "em" | "cite" => match &inherited_style {
                            InlineStyle::Bold | InlineStyle::BoldItalic => InlineStyle::BoldItalic,
                            _ => InlineStyle::Italic,
                        },
                        _ => inherited_style.clone(),
                    };
                    let new_link = if tag == "a" {
                        elem.attr("href").or(link_url).filter(|href| {
                            let value = href.trim().to_ascii_lowercase();
                            !value.contains(':')
                                || ["http:", "https:", "mailto:", "tel:"]
                                    .iter()
                                    .any(|scheme| value.starts_with(scheme))
                        })
                    } else {
                        link_url
                    };
                    spans.extend(collect_spans(elem_ref, new_style, new_link));
                }
            }
            _ => {}
        }
    }
    spans
}

fn collect_list(parent: ElementRef, blocks: &mut Vec<ContentBlock>, ordered: bool) {
    let mut index = 1;
    for child in parent.children() {
        if let scraper::Node::Element(elem) = child.value() {
            let tag: &str = &elem.name.local;
            if tag == "li" {
                if let Some(li_ref) = ElementRef::wrap(child) {
                    let prefix = if ordered {
                        format!("{}. ", index)
                    } else {
                        "  \u{2022} ".to_string()
                    };
                    let mut spans = vec![TextSpan {
                        text: prefix,
                        style: InlineStyle::Normal,
                        link_url: None,
                        correction: None,
                    }];
                    spans.extend(collect_spans(li_ref, InlineStyle::Normal, None));
                    if spans.len() > 1 {
                        blocks.push(ContentBlock::Paragraph {
                            native_style: Default::default(),
                            spans,
                            anchor_id: None,
                        });
                    }
                    index += 1;
                }
            }
        }
    }
}

fn collect_table(parent: ElementRef, blocks: &mut Vec<ContentBlock>) {
    let row_sel = Selector::parse("tr").expect("valid selector");
    for row in parent.select(&row_sel) {
        let mut row_spans = Vec::new();
        for cell_child in row.children() {
            if let scraper::Node::Element(elem) = cell_child.value() {
                let tag: &str = &elem.name.local;
                if matches!(tag, "td" | "th") {
                    if let Some(cell_ref) = ElementRef::wrap(cell_child) {
                        if !row_spans.is_empty() {
                            row_spans.push(TextSpan {
                                text: " | ".to_string(),
                                style: InlineStyle::Normal,
                                link_url: None,
                                correction: None,
                            });
                        }
                        let style = if tag == "th" {
                            InlineStyle::Bold
                        } else {
                            InlineStyle::Normal
                        };
                        row_spans.extend(collect_spans(cell_ref, style, None));
                    }
                }
            }
        }
        if has_visible_text(&row_spans) {
            blocks.push(ContentBlock::Paragraph {
                native_style: Default::default(),
                spans: row_spans,
                anchor_id: None,
            });
        }
    }
}

fn has_visible_text(spans: &[TextSpan]) -> bool {
    spans.iter().any(|s| !s.text.trim().is_empty())
}

fn normalize_whitespace(s: &str) -> String {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.is_empty() {
        return String::new();
    }
    let mut result = String::new();
    if s.starts_with(char::is_whitespace) {
        result.push(' ');
    }
    result.push_str(&parts.join(" "));
    if s.ends_with(char::is_whitespace) && s.len() > 1 {
        result.push(' ');
    }
    result
}

#[cfg(test)]
mod rendering_tests {
    use super::*;
    fn text(block: &ContentBlock) -> String {
        match block {
            ContentBlock::Paragraph { spans, .. } | ContentBlock::Heading { spans, .. } => {
                spans.iter().map(|s| s.text.as_str()).collect()
            }
            _ => String::new(),
        }
    }
    #[test]
    fn supplemental_paragraph_images_keep_canonical_block_numbers_and_text() {
        let mut resources = HashMap::new();
        resources.insert("OPS/img.png".into(), vec![1, 2, 3]);
        let html = "<body><br/><h1>Title</h1><p><img src='img.png'/></p><p id='one'>中<b>😀</b>é</p><img src='img.png'/><p>Next</p><p><img src='img.png'/></p><br/></body>";
        let original = parse_html_blocks(html, "OPS/chapter.xhtml", &resources);
        assert_eq!(original.len(), 4);
        assert_eq!(text(&original[0]), "Title");
        assert_eq!(text(&original[1]), "中😀é");
        assert!(matches!(original[2], ContentBlock::Image { .. }));
        let rendered = parse_render_blocks(html, "OPS/chapter.xhtml", &resources);
        assert_eq!(rendered.len(), 6);
        assert_eq!(
            rendered
                .iter()
                .map(|(index, _, _)| *index)
                .collect::<Vec<_>>(),
            vec![0, 1, 1, 2, 3, 3]
        );
        assert_eq!(rendered.last().unwrap().1, 4); // image after final paragraph anchors at its scalar end
        assert_eq!(text(&rendered[2].2), text(&original[1]));
        assert_eq!(text(&rendered[4].2), text(&original[3]));
        assert!(matches!(rendered[1].2, ContentBlock::Image { .. }));
    }
    #[test]
    fn pictures_before_and_after_nested_text_keep_their_order() {
        let resources = HashMap::from([("img.png".to_string(), vec![1, 2, 3])]);
        let html = "<body><p> <img src='img.png' alt='one'/><b>正文</b><span><img src='img.png' alt='two'/></span></p><p>续文</p></body>";
        let rendered = parse_render_blocks(html, "c.xhtml", &resources);
        assert_eq!(rendered.len(), 4);
        assert_eq!(text(&rendered[1].2), "正文");
        assert_eq!(text(&rendered[3].2), "续文");
        assert_eq!((rendered[1].0, rendered[3].0), (0, 1));
        assert!(
            matches!(&rendered[0].2, ContentBlock::Image { alt: Some(alt), .. } if alt == "one")
        );
        assert!(
            matches!(&rendered[2].2, ContentBlock::Image { alt: Some(alt), .. } if alt == "two")
        );
    }

    #[test]
    fn media_does_not_resurrect_trimmed_canonical_blank_lines() {
        let mut images = HashMap::new();
        images.insert("img.png".into(), vec![1]);
        let html = "<body><p><img src='img.png'/></p><br/><p>Body</p><br/><p><img src='img.png'/></p></body>";
        assert_eq!(parse_html_blocks(html, "c.xhtml", &images).len(), 1);
        let rendered = parse_render_blocks(html, "c.xhtml", &images);
        assert!(rendered.iter().all(|(i, _, _)| *i == 0));
        assert_eq!(rendered.last().unwrap().1, 4);
    }
    #[test]
    fn empty_or_blank_only_chapters_are_safe_in_both_parsers() {
        for html in ["<body></body>", "<body><br/><br/></body>"] {
            assert!(parse_html_blocks(html, "c.xhtml", &HashMap::new()).is_empty());
            assert!(parse_render_blocks(html, "c.xhtml", &HashMap::new()).is_empty());
        }
    }
}
