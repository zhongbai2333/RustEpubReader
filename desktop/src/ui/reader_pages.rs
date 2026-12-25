//! Page and spread rendering for static, slide and cover turns.
use super::{
    page_curl::{destination, PagePosition},
    reader_block::{
        chapter_highlights, render_content_layout, ChapterContent, ContentSlice, ContentStyle,
    },
    reader_navigation::ChapterLanding,
    reader_pagination::PageRanges,
    reader_state::DUAL_COLUMN_GAP,
};
use crate::app::ReaderApp;
use eframe::egui::{self, Color32, FontId, Rect, UiBuilder, Vec2};

pub(crate) struct PageTransition {
    from: PagePosition,
    target_chapter: usize,
    previous_ranges: Option<PageRanges>,
    direction: f32,
    progress: f32,
}

impl PageTransition {
    fn offsets(&self, width: f32, cover: bool) -> (Vec2, Vec2) {
        let distance = width * self.direction;
        let outgoing = if cover { 0. } else { -self.progress * distance };
        (
            egui::vec2(outgoing, 0.),
            egui::vec2((1. - self.progress) * distance, 0.),
        )
    }
}

impl ReaderApp {
    pub(crate) fn cancel_page_turn(&mut self) {
        self.page_curl.clear();
        self.page_transition = None;
        self.reader_navigation.pending_chapter_turn = None;
    }

    pub(crate) fn turn_reader_page(&mut self, forward: bool) {
        if self.reader_page_animation == "Realistic" && !self.scroll_mode {
            self.request_curl_turn(forward, None);
            return;
        }
        // Do not interpret a repeated key against the previous chapter's pagination.
        if self.reader_navigation.pending_chapter_turn.is_some() {
            return;
        }
        let from = PagePosition {
            chapter: self.current_chapter,
            page: self.current_page,
        };
        let Some(target) = destination(
            from,
            self.total_pages,
            0,
            self.total_chapters(),
            self.is_dual_column && !self.scroll_mode,
            forward,
        ) else {
            return;
        };
        let direction = if forward { 1. } else { -1. };
        if target.chapter == from.chapter {
            self.trigger_page_animation_to(target.page, direction);
            return;
        }

        // The chapter window retains adjacent chapters. Only their old pagination
        // needs to survive reflow, not a copy of every text span and illustration.
        let previous_ranges = std::mem::take(&mut self.page_block_ranges);
        let transition = self.animation_enabled().then_some(PageTransition {
            from,
            target_chapter: target.chapter,
            previous_ranges: Some(previous_ranges),
            direction,
            progress: 0.,
        });
        let landing = if forward {
            self.next_chapter();
            ChapterLanding::First
        } else {
            self.prev_chapter();
            ChapterLanding::Last
        };
        self.reader_navigation.pending_chapter_turn = Some(landing);
        self.page_transition = transition;
    }

    fn animation_enabled(&self) -> bool {
        !self.scroll_mode && !matches!(self.reader_page_animation.as_str(), "None" | "Realistic")
    }

    pub(crate) fn trigger_page_animation_to(&mut self, target_page: usize, direction: f32) {
        if self.reader_page_animation == "Realistic" && !self.scroll_mode {
            self.request_curl_turn(direction >= 0., Some(target_page));
            return;
        }
        let changed = self.current_page != target_page;
        self.page_transition = (changed && self.animation_enabled()).then_some(PageTransition {
            from: PagePosition {
                chapter: self.current_chapter,
                page: self.current_page,
            },
            target_chapter: self.current_chapter,
            previous_ranges: None,
            direction: if direction < 0. { -1. } else { 1. },
            progress: 0.,
        });
        self.current_page = target_page;
        if changed {
            self.tts_detach_view();
        }
    }

    pub(super) fn advance_page_transition(&mut self, ctx: &egui::Context) {
        if !self.animation_enabled() {
            self.page_transition = None;
            return;
        }
        let Some(turn) = &mut self.page_transition else {
            return;
        };
        turn.progress += self.reader_page_animation_speed;
        if turn.progress >= 1. || turn.target_chapter != self.current_chapter {
            self.page_transition = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    pub(super) fn render_flat_pages(
        &self,
        ui: &mut egui::Ui,
        viewport: Rect,
        dual: bool,
        style: ContentStyle<'_>,
        clicked_link: &mut Option<String>,
    ) {
        let Some(book) = &self.book else { return };
        let layout = SpreadLayout {
            viewport,
            dual,
            style,
        };
        let highlights = chapter_highlights(self.book_config.as_ref(), self.current_chapter);
        let current = ChapterContent {
            index: self.current_chapter,
            chapter: &book.chapters[self.current_chapter],
            highlights: &highlights,
        };
        let incoming = self.page_transition.as_ref().map(|turn| {
            let cover = self.reader_page_animation == "Cover";
            let (outgoing, incoming) = turn.offsets(viewport.width(), cover);
            if let Some(ranges) = &turn.previous_ranges {
                if let Some(chapter) = book.chapters.get(turn.from.chapter) {
                    let previous = chapter_highlights(self.book_config.as_ref(), turn.from.chapter);
                    let content = ChapterContent {
                        index: turn.from.chapter,
                        chapter,
                        highlights: &previous,
                    };
                    layout.paint(
                        ui,
                        &content,
                        ranges,
                        turn.from.page,
                        Some(outgoing),
                        clicked_link,
                    );
                }
            } else {
                layout.paint(
                    ui,
                    &current,
                    &self.page_block_ranges,
                    turn.from.page,
                    Some(outgoing),
                    clicked_link,
                );
            }
            if cover {
                cover_shadow(ui, viewport, incoming, turn.direction > 0.);
            }
            incoming
        });
        layout.paint(
            ui,
            &current,
            &self.page_block_ranges,
            self.current_page,
            incoming,
            clicked_link,
        );
        if dual && incoming.is_none() {
            let x = viewport.center().x;
            ui.painter().line_segment(
                [
                    egui::pos2(x, viewport.top() + 20.),
                    egui::pos2(x, viewport.bottom() - 20.),
                ],
                egui::Stroke::new(1_f32, Color32::from_gray(80)),
            );
        }
        ui.painter().text(
            egui::pos2(viewport.right() - 20., viewport.top() + 8.),
            egui::Align2::RIGHT_TOP,
            page_label(self.current_page, self.total_pages, dual),
            FontId::proportional(13.),
            Color32::GRAY,
        );
    }
}

fn page_label(page: usize, total: usize, dual: bool) -> String {
    if dual && page + 1 < total {
        format!("{}-{} / {}", page + 1, page + 2, total)
    } else {
        format!("{} / {}", page + 1, total)
    }
}

struct SpreadLayout<'a> {
    viewport: Rect,
    dual: bool,
    style: ContentStyle<'a>,
}

impl SpreadLayout<'_> {
    fn column(&self, right: bool) -> Rect {
        if !self.dual {
            return self.viewport;
        }
        let width = (self.viewport.width() - DUAL_COLUMN_GAP) * 0.5;
        let offset = if right { width + DUAL_COLUMN_GAP } else { 0. };
        Rect::from_min_size(
            self.viewport.min + egui::vec2(offset, 0.),
            egui::vec2(width, self.viewport.height()),
        )
    }

    fn paint(
        &self,
        ui: &mut egui::Ui,
        content: &ChapterContent<'_>,
        ranges: &PageRanges,
        page: usize,
        offset: Option<Vec2>,
        clicked_link: &mut Option<String>,
    ) {
        let total = ranges.len().max(1);
        let columns = if self.dual { 2 } else { 1 };
        let first = page.min(total - 1) / columns * columns;
        // Cover both the gutter and the empty half of a final, unpaired spread.
        if let Some(offset) = offset {
            let sheet = self.viewport.translate(offset).intersect(self.viewport);
            if !sheet.is_positive() {
                return;
            }
            ui.painter().rect_filled(sheet, 0., self.style.bg_color);
        }
        for column in 0..columns {
            let index = first + column;
            if index >= total {
                break;
            }
            let rect = self
                .column(column == 1)
                .translate(offset.unwrap_or_default());
            let mut draw = |ui: &mut egui::Ui| {
                if offset.is_some() {
                    let clip = rect.intersect(self.viewport).intersect(ui.clip_rect());
                    if !clip.is_positive() {
                        return;
                    }
                    ui.set_clip_rect(clip);
                }
                let (start, end) = ranges
                    .get(index)
                    .copied()
                    .unwrap_or((0, content.chapter.blocks.len()));
                render_content_layout(
                    ui,
                    self.style,
                    content,
                    ContentSlice {
                        blocks: start..end,
                        show_title: index == 0,
                        fragment: ranges.fragment(index),
                    },
                    clicked_link,
                );
            };
            if offset.is_none() && !self.dual {
                draw(ui);
                return;
            }
            ui.allocate_new_ui(UiBuilder::new().max_rect(rect), draw);
        }
    }
}

fn cover_shadow(ui: &egui::Ui, viewport: Rect, incoming: Vec2, forward: bool) {
    let painter = ui.painter().with_clip_rect(viewport);
    let page = viewport.translate(incoming);
    let width = 28. / 8.;
    let start = if forward {
        page.left() - 28.
    } else {
        page.right()
    };
    for i in 0..8 {
        let x = start + i as f32 * width;
        let alpha = if forward { i + 1 } else { 8 - i };
        let rect = Rect::from_min_size(egui::pos2(x, page.top()), egui::vec2(width, page.height()));
        painter.rect_filled(rect, 0., Color32::from_black_alpha((alpha * 70 / 8) as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_moves_both_layers_cover_only_moves_the_incoming_layer() {
        for direction in [1., -1.] {
            let transition = PageTransition {
                from: PagePosition {
                    chapter: 1,
                    page: 2,
                },
                target_chapter: 1,
                previous_ranges: None,
                progress: 0.25,
                direction,
            };
            let (outgoing, incoming) = transition.offsets(400., false);
            assert_eq!(outgoing.x, -100. * direction);
            assert_eq!(incoming.x, 300. * direction);
            assert_eq!(transition.offsets(400., true), (Vec2::ZERO, incoming));
        }
    }

    #[test]
    fn page_labels_skip_a_blank_facing_page() {
        assert_eq!(page_label(2, 4, true), "3-4 / 4");
        assert_eq!(page_label(2, 3, true), "3 / 3");
        assert_eq!(page_label(2, 4, false), "3 / 4");
    }
}
