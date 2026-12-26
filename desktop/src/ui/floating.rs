//! A compact presentation of the open book. Positions use EPUB scalar offsets,
//! never the temporary line or page numbers of the floating viewport.
use super::{reader_images, reader_navigation::ReaderLocation as Point};
use crate::app::shortcuts::{shortcut_label, Action, Bindings, FLOATING};
use crate::app::{AppView, ReaderApp};
use eframe::egui::{self, vec2, Color32, Key, ViewportCommand as Cmd};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, HotKeyState};
use reader_core::{epub::ContentBlock, floating::PageTiming};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[cfg(test)]
use {crate::app::shortcuts::ctrl_alt, global_hotkey::hotkey::Code};

mod shortcuts;
use shortcuts::{default_hide_key, pressed_key, recorded_shortcut, HidePress, Shortcuts};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawer {
    Speech,
    Settings,
}
impl Drawer {
    fn height(self) -> f32 {
        match self {
            Self::Speech => 52.,
            Self::Settings => 222.,
        }
    }
}

// Fully transparent windows can lose native pointer-enter events. On platforms
// with desktop coordinates, check the live pointer without moving or hiding the window.
fn pointer_inside(ctx: &egui::Context) -> bool {
    // Prefer local pointer coordinates while the window is handling input.
    // A remote or accessibility pointer need not share the hardware cursor.
    let local = ctx.input(|i| {
        i.pointer
            .hover_pos()
            .is_some_and(|p| i.screen_rect().contains(p))
    });
    if local && ctx.input(|i| i.focused) {
        return true;
    }
    #[cfg(all(not(test), target_os = "macos"))]
    if let Some(bounds) = ctx.input(|i| i.viewport().inner_rect) {
        use core_graphics::{
            event::CGEvent,
            event_source::{CGEventSource, CGEventSourceStateID},
        };
        if let Ok(event) =
            CGEventSource::new(CGEventSourceStateID::CombinedSessionState).and_then(CGEvent::new)
        {
            let point = event.location();
            let scale = ctx.zoom_factor();
            return bounds.contains(egui::pos2(point.x as f32 / scale, point.y as f32 / scale));
        }
    }
    #[cfg(all(not(test), target_os = "windows"))]
    if let Some(bounds) = ctx.input(|i| i.viewport().inner_rect) {
        let mut point = windows_sys::Win32::Foundation::POINT::default();
        // SAFETY: the writable POINT lives through this synchronous API call.
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) } != 0 {
            let scale = ctx.pixels_per_point();
            return bounds.contains(egui::pos2(point.x as f32 / scale, point.y as f32 / scale));
        }
    }
    local
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Palette {
    background: Option<[u8; 3]>,
    ink: Option<[u8; 3]>,
    transparency: u8,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct FloatingStyle {
    images: bool,
    image_seconds: u8,
    speed: usize,
    paper: bool,
    themes: [Palette; 2],
    opacity: u8,
    font: f32,
    #[serde(default = "default_hide_key")]
    pub(crate) hide_key: HotKey,
}

impl Default for FloatingStyle {
    fn default() -> Self {
        Self {
            paper: false,
            images: true,
            image_seconds: 5,
            speed: 300,
            themes: [Palette::default(); 2],
            opacity: 242,
            font: 19.,
            hide_key: default_hide_key(),
        }
    }
}

impl FloatingStyle {
    fn palette(self) -> Palette {
        self.themes[self.paper as usize]
    }
    fn light(self) -> bool {
        self.palette().background.map_or(self.paper, |[r, g, b]| {
            r as u32 * 299 + g as u32 * 587 + b as u32 * 114 >= 145000
        })
    }
}

struct DrawerTransition {
    start: f64,
    base: f32,
    from: f32,
    outgoing: Option<Drawer>,
    shrink_sent: bool,
}

struct DrawerGeometry {
    rect: egui::Rect,
    extra: f32,
    visible: Option<Drawer>,
}

impl DrawerTransition {
    const DURATION: f64 = 0.25;

    fn height(&self, now: f64, to: f32) -> f32 {
        let t = ((now - self.start) / Self::DURATION).clamp(0., 1.) as f32;
        egui::lerp(self.from..=to, t * t * (3. - 2. * t))
    }
}

struct AutoTurn {
    started: Instant,
    after_manual_turn: bool,
}

pub(crate) struct FloatingReader {
    stealth: bool,
    drawer: Option<Drawer>,
    pub(crate) gain: f32,
    original: egui::Vec2,
    position: Option<egui::Pos2>,
    maximized: bool,
    fullscreen: bool,
    style: FloatingStyle,
    transition: Option<DrawerTransition>,
    #[cfg(target_os = "macos")]
    drawable_size: egui::Vec2,
    #[cfg(target_os = "macos")]
    original_placement: Option<objc2_app_kit::NSViewLayerContentsPlacement>,
    layout: Option<ChapterLayout>,
    pinned: bool,
    bindings: Bindings,
    shortcuts: Option<Shortcuts>,
    hide_press: HidePress,
    recording: bool,
    shortcut_error: Option<&'static str>,
    hidden: bool,
    auto_turn: Option<AutoTurn>,
    history: Vec<PageStop>,
    occurrence: usize,
    pending_turn: Option<(Instant, i32)>,
    selected_image: usize,
    zoom: f32,
    pan: egui::Vec2,
    preview: Option<egui::Vec2>,
    last: Point,
    wheel: f32,
}

// Layout the chapter once per viewport. Each page holds slices of the same
// wrapped paragraphs, so painting, navigation and progress agree on line breaks.
struct ChapterLayout {
    key: (usize, egui::Vec2, f32, f32, bool),
    pages: Vec<Page>,
    images_enabled: bool,
}

struct Slice {
    block: usize,
    galley: Arc<egui::Galley>,
    top: f32,
    offset: f32,
    height: f32,
}

#[derive(Default)]
struct Page {
    start: Point,
    slices: Vec<Slice>,
    pictures: Vec<Picture>,
    timing: PageTiming,
}

struct Picture {
    data: Arc<Vec<u8>>,
    alt: Option<String>,
    rect: egui::Rect,
}

// Several illustrations and their paragraph can share one book location.
// Only the window needs this ordinal. Never save it as a character offset.
type PageStop = (Point, usize);

impl ChapterLayout {
    fn index(&self, at: Point) -> usize {
        let i = self.pages.partition_point(|page| page.start < at);
        if self.pages.get(i).is_some_and(|p| p.start == at) {
            i
        } else {
            i.saturating_sub(1)
        }
    }

    fn stop(&self, index: usize) -> PageStop {
        let start = self.pages[index].start;
        (start, index - self.index(start))
    }

    fn locate(&self, point: Point, occurrence: usize) -> usize {
        let first = self.index(point);
        let candidate = first.saturating_add(occurrence);
        if self.pages.get(candidate).is_some_and(|p| p.start == point) {
            candidate
        } else {
            first
        }
    }

    fn measure(
        app: &mut ReaderApp,
        painter: &egui::Painter,
        chapter: usize,
        size: egui::Vec2,
        font: f32,
        header: bool,
    ) -> Result<Self, String> {
        // Lazy chapter reads return the raw blocks. Use the same prepared
        // chapter as the full reader, including when paging backwards.
        if !app.native_applied.contains_key(&chapter) || app.native_book_path != app.book_path {
            app.prepare_reader_chapters(chapter)?;
        }
        let book = app.book.as_ref().unwrap();
        let ch = book
            .chapters
            .get(chapter)
            .ok_or("Reading chapter is out of range")?;
        let mut pages = Vec::new();
        let mut page = Page::default();
        let mut top = 0.;
        let face = egui::FontId::new(font, egui::FontFamily::Name("ReaderFont".into()));
        let images_enabled = app.floating_style.images && !(app.tts_playing && app.tts_follow_view);
        let repeated_heading = if header {
            ch.repeated_opening_heading()
        } else {
            None
        };
        for (block, char_offset, content) in book.render_chapter(chapter)? {
            if let ContentBlock::Image { data, alt, .. } = content {
                if !images_enabled {
                    continue;
                }
                let fitted = reader_images::fitted_size(&data, size.x, size.y)
                    .unwrap_or(vec2(size.x, (font * 1.4).min(size.y)));
                let standalone = fitted.y > size.y * 0.5;
                if top > 0. && (standalone || top + fitted.y > size.y) {
                    pages.push(std::mem::take(&mut page));
                    top = 0.;
                }
                if top == 0. {
                    page.start = Point {
                        chapter,
                        block,
                        char_offset,
                    };
                }
                let center = egui::pos2(
                    size.x / 2.,
                    if standalone {
                        size.y / 2.
                    } else {
                        top + fitted.y / 2.
                    },
                );
                page.pictures.push(Picture {
                    data,
                    alt,
                    rect: egui::Rect::from_center_size(center, fitted),
                });
                top += fitted.y + 5.;
                if standalone {
                    pages.push(std::mem::take(&mut page));
                    top = 0.;
                }
                continue;
            }
            if repeated_heading == Some(block) && pages.is_empty() && page.pictures.is_empty() {
                continue;
            }
            let item = &ch.blocks[block];
            let text = item.source_text();
            if text.trim().is_empty() {
                continue;
            }
            let mut job = egui::text::LayoutJob::simple(text, face.clone(), Color32::WHITE, size.x);
            job.sections[0].format.line_height = Some(font * 1.38);
            if let ContentBlock::Paragraph { native_style, .. } = item {
                // Layout-only space keeps source offsets intact across page breaks and TTS.
                job.sections[0].leading_space = native_style
                    .indent_length
                    .as_ref()
                    .map_or_else(
                        || font * native_style.indent.unwrap_or(app.text_indent as f32),
                        |length| length.resolve(font, size.x),
                    )
                    .clamp(0., (size.x - font).max(0.));
            }
            let galley = painter.layout_job(job);
            let mut offset = 0;
            for row in &galley.rows {
                let n = row.char_count_including_newline();
                if n == 0 {
                    continue;
                }
                if top + row.rect.height() > size.y + 0.1 && top > 0. {
                    pages.push(std::mem::take(&mut page));
                    top = 0.;
                }
                if top == 0. {
                    page.start = Point {
                        chapter,
                        block,
                        char_offset: offset,
                    };
                }
                if page.slices.last().is_none_or(|s| s.block != block) {
                    page.slices.push(Slice {
                        block,
                        galley: galley.clone(),
                        top,
                        offset: row.rect.top(),
                        height: 0.,
                    });
                }
                let slice = page.slices.last_mut().unwrap();
                slice.height = row.rect.bottom() - slice.offset;
                top = slice.top + slice.height;
                page.timing
                    .add_text(row.glyphs.iter().map(|glyph| glyph.chr));
                offset += n;
            }
            top += 4.;
        }
        if top > 0. || pages.is_empty() {
            pages.push(page);
        }
        pages[0].start = Point {
            chapter,
            ..Default::default()
        };
        Ok(Self {
            key: (
                chapter,
                size,
                font,
                painter.ctx().pixels_per_point(),
                header,
            ),
            pages,
            images_enabled,
        })
    }
}

struct Screen {
    next: Option<PageStop>,
    previous: Option<PageStop>,
    timing: PageTiming,
    image: bool,
    number: usize,
    total: usize,
}

struct FloatingColors {
    base: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
}

impl FloatingReader {
    fn previous_stop(
        &mut self,
        app: &mut ReaderApp,
        ctx: &egui::Context,
        at: Point,
        previous: Option<PageStop>,
    ) -> Option<PageStop> {
        self.history.pop().or(previous).or_else(|| {
            let chapter = at.chapter.checked_sub(1)?;
            let layout = self.layout.as_ref()?;
            let (_, size, font, _, header) = layout.key;
            let prior =
                ChapterLayout::measure(app, &ctx.debug_painter(), chapter, size, font, header)
                    .ok()?;
            let point = prior.stop(prior.pages.len() - 1);
            self.layout = Some(prior);
            Some(point)
        })
    }

    fn set_hidden(&mut self, ctx: &egui::Context, hidden: bool) {
        self.hidden = hidden;
        self.auto_turn = None;
        // Only a completely hidden window should let clicks reach the app behind it.
        // Hover-to-reveal still needs pointer events across the entire window.
        ctx.send_viewport_cmd(Cmd::MousePassthrough(hidden));
        ctx.request_repaint();
    }

    fn toggle_drawer(&mut self, ctx: &egui::Context, requested: Drawer) {
        let now = ctx.input(|i| i.time);
        let size = ctx.screen_rect().size();
        let old = self.drawer.map_or(0., Drawer::height);
        let (base, from) = if let Some(motion) = &self.transition {
            (motion.base, motion.height(now, old))
        } else {
            let from = old.min((size.y - 100.).max(0.));
            (size.y - from, from)
        };
        self.recording = false;
        self.shortcut_error = None;
        let outgoing = self.drawer;
        self.drawer = (outgoing != Some(requested)).then_some(requested);
        let target = self.drawer.map_or(0., Drawer::height);
        self.transition = Some(DrawerTransition {
            start: now,
            base,
            from,
            outgoing,
            shrink_sent: false,
        });

        // Resize the backing surface only once. Keep the unused area clear
        // while the drawer slides down, or until it has fully retracted.
        if base + target > size.y + 0.5 {
            ctx.send_viewport_cmd(Cmd::InnerSize(vec2(size.x, base + target)));
        }
        ctx.request_repaint();
    }

    // A programmatic AppKit resize can reach egui before glutin handles
    // the resize event. Sync the drawable before painting the first new frame.
    #[cfg(target_os = "macos")]
    #[allow(deprecated)] // eframe's glow backend uses NSOpenGLContext.
    fn sync_drawable(&mut self, size: egui::Vec2) {
        if self.drawable_size != size {
            self.drawable_size = size;
            if let (Some(mtm), Some(gl)) = (
                objc2::MainThreadMarker::new(),
                objc2_app_kit::NSOpenGLContext::currentContext(),
            ) {
                // The compositor may still have the previous window height for
                // one frame. Anchor the pixels instead of scaling the new frame
                // into the old bounds. Keep the main reader's original policy.
                if self.original_placement.is_none() {
                    if let Some(view) = gl.view(mtm) {
                        self.original_placement = Some(view.layerContentsPlacement());
                        view.setLayerContentsPlacement(
                            objc2_app_kit::NSViewLayerContentsPlacement::TopLeft,
                        );
                    }
                }
                gl.update(mtm);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[allow(deprecated)]
    fn restore_layer_placement(&self) {
        if let (Some(original), Some(mtm), Some(gl)) = (
            self.original_placement,
            objc2::MainThreadMarker::new(),
            objc2_app_kit::NSOpenGLContext::currentContext(),
        ) {
            if let Some(view) = gl.view(mtm) {
                view.setLayerContentsPlacement(original);
            }
        }
    }

    fn drawer_geometry(&mut self, ctx: &egui::Context) -> DrawerGeometry {
        let mut rect = ctx.screen_rect();
        let target = self.drawer.map_or(0., Drawer::height);
        let Some(motion) = &mut self.transition else {
            return DrawerGeometry {
                rect,
                extra: target.min((rect.height() - 100.).max(0.)),
                visible: self.drawer,
            };
        };

        let now = ctx.input(|i| i.time);
        let available = (rect.height() - motion.base).max(0.);
        let height = motion.height(now, target).round().min(available);
        rect.set_height(motion.base.min(rect.height()) + height);
        let visible = self.drawer.or(motion.outgoing);
        let elapsed = now - motion.start;
        if elapsed < DrawerTransition::DURATION {
            ctx.request_repaint();
        } else if available > target + 0.5 && !motion.shrink_sent {
            motion.shrink_sent = true;
            ctx.send_viewport_cmd(Cmd::InnerSize(vec2(rect.width(), motion.base + target)));
            ctx.request_repaint();
        } else if motion.shrink_sent
            && available > target + 0.5
            && elapsed < DrawerTransition::DURATION + 0.15
        {
            ctx.request_repaint();
        } else {
            self.transition = None;
        }
        DrawerGeometry {
            rect,
            extra: height,
            visible,
        }
    }

    fn colors(&self) -> FloatingColors {
        let rgb = Color32::from_rgb;
        let mut colors = if self.style.light() {
            FloatingColors {
                base: rgb(249, 244, 232),
                text: rgb(39, 46, 44),
                muted: rgb(77, 97, 92),
                accent: rgb(25, 105, 88),
            }
        } else {
            FloatingColors {
                base: rgb(24, 37, 44),
                text: rgb(243, 246, 245),
                muted: rgb(181, 200, 201),
                accent: rgb(139, 227, 201),
            }
        };
        if let Some([r, g, b]) = self.style.palette().background {
            colors.base = rgb(r, g, b);
        }
        colors
    }
    fn preview(&mut self, ctx: &egui::Context) {
        self.zoom = 1.;
        self.pan = egui::Vec2::ZERO;
        self.pending_turn = None;
        if let Some(size) = self.preview.take() {
            ctx.send_viewport_cmd(Cmd::InnerSize(size));
        } else {
            self.preview = Some(ctx.screen_rect().size());
            let size = ctx.input(|i| i.viewport().monitor_size.unwrap_or(vec2(1100., 800.)));
            ctx.send_viewport_cmd(Cmd::InnerSize(
                (size * 0.62)
                    .min(vec2(850., 720.))
                    .max(ctx.screen_rect().size()),
            ));
        }
    }
    fn resize_handles(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let ctx = ui.ctx();
        let grip = egui::Rect::from_min_size(rect.max - vec2(15., 15.), vec2(15., 15.));
        ui.painter().line_segment(
            [
                grip.left_bottom() - vec2(0., 3.),
                grip.right_top() - vec2(3., 0.),
            ],
            (2., Color32::GRAY),
        );
        // winit doesn't implement drag_resize_window on macOS.
        // Use pointer displacement relative to a stable top-left origin.
        let right =
            egui::Rect::from_min_max(rect.right_top() - vec2(10., 0.), rect.max - vec2(0., 16.));
        let bottom =
            egui::Rect::from_min_max(rect.left_bottom() - vec2(0., 8.), rect.max - vec2(16., 0.));
        for (id, area, cursor) in [
            (0, grip, egui::CursorIcon::ResizeNwSe),
            (1, right, egui::CursorIcon::ResizeHorizontal),
            (2, bottom, egui::CursorIcon::ResizeVertical),
        ] {
            let resize = ui
                .interact(area, ui.id().with(("resize", id)), egui::Sense::drag())
                .on_hover_cursor(cursor);
            if resize.dragged() {
                let size = rect.size();
                let delta = resize.drag_delta();
                let width = if id == 2 {
                    size.x
                } else {
                    (size.x + delta.x).max(320.)
                };
                let height = if id == 1 {
                    size.y
                } else {
                    (size.y + delta.y).max(100. + self.drawer.map_or(0., Drawer::height))
                };
                if id == 0 {
                    self.style.font = (self.style.font * width / size.x.max(1.)).clamp(12., 34.);
                }
                ctx.send_viewport_cmd(Cmd::InnerSize(vec2(width, height)));
            }
        }
    }
    fn sync_pin(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(Cmd::WindowLevel(if self.pinned {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
    }
    fn settings(&mut self, ui: &mut egui::Ui, i18n: &reader_core::i18n::I18n, header: bool) {
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical()
            .max_height(ui.available_height())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 24.;
                ui.spacing_mut().button_padding = vec2(8., 4.);
                ui.spacing_mut().item_spacing = vec2(12., 5.);
                ui.spacing_mut().slider_width = (ui.available_width() - 178.).clamp(76., 210.);
                let colors = self.colors();
                let subdued = if self.style.light() {
                    Color32::from_rgb(223, 227, 216)
                } else {
                    Color32::from_rgb(49, 67, 74)
                };
                ui.visuals_mut().widgets.inactive.weak_bg_fill = subdued;
                ui.visuals_mut().widgets.inactive.bg_fill = subdued;
                ui.visuals_mut().widgets.hovered.weak_bg_fill = colors.accent.gamma_multiply(0.35);
                ui.visuals_mut().selection.bg_fill = colors.accent.gamma_multiply(0.45);
                ui.visuals_mut().slider_trailing_fill = true;
                if !header {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.stealth, i18n.t("floating.stealth"))
                            .on_hover_text(i18n.t("floating.stealth_hint"));
                        if ui
                            .checkbox(&mut self.pinned, i18n.t("floating.pin"))
                            .changed()
                        {
                            self.sync_pin(&ctx);
                        }
                    });
                    ui.separator();
                }
                let palette = &mut self.style.themes[self.style.paper as usize];
                ui.horizontal_wrapped(|ui| {
                    for (label, slot, fallback) in [
                        (
                            "settings.background_color",
                            &mut palette.background,
                            colors.base,
                        ),
                        ("settings.text_color", &mut palette.ink, colors.text),
                    ] {
                        let mut rgb = slot.unwrap_or([fallback.r(), fallback.g(), fallback.b()]);
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            *slot = Some(rgb);
                        }
                        ui.label(i18n.t(label));
                    }
                });
                ui.add(
                    egui::Slider::new(&mut palette.transparency, 0..=80)
                        .suffix("%")
                        .text(i18n.t("floating.text_transparency")),
                );
                let mut transparency =
                    (100. - self.style.opacity as f32 * 100. / 255.).round() as u8;
                if ui
                    .add(
                        egui::Slider::new(&mut transparency, 0..=100)
                            .suffix("%")
                            .text(i18n.t("floating.opacity")),
                    )
                    .changed()
                {
                    self.style.opacity = (255. * (100 - transparency) as f32 / 100.).round() as u8;
                }
                ui.add(
                    egui::Slider::new(&mut self.style.font, 12.0..=34.0)
                        .text(i18n.t("settings.font_size_label")),
                );
                ui.add(
                    egui::Slider::new(&mut self.style.speed, 120..=900)
                        .text(i18n.t("floating.speed")),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.style.images, i18n.t("floating.images"));
                    ui.add_enabled(
                        self.style.images,
                        egui::DragValue::new(&mut self.style.image_seconds).range(1..=30),
                    );
                    ui.label(i18n.t("floating.image_seconds"));
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button(i18n.t("appearance.reset_custom")).clicked() {
                        self.style.themes[self.style.paper as usize] = Palette::default();
                        self.style.opacity = FloatingStyle::default().opacity;
                    }
                    if ui
                        .add_enabled(
                            !self.recording && self.available(self.style.hide_key),
                            egui::Button::new(i18n.t("floating.hide")),
                        )
                        .clicked()
                    {
                        self.set_hidden(&ctx, true);
                        self.toggle_drawer(&ctx, Drawer::Settings);
                    }
                    let label = if self.recording {
                        i18n.t("floating.shortcut_wait").to_owned()
                    } else {
                        shortcut_label(self.style.hide_key)
                    };
                    let binding = ui
                        .add_enabled(
                            self.shortcuts.is_some(),
                            egui::Button::new(label).selected(self.recording),
                        )
                        .on_hover_text(i18n.t("floating.shortcut_hint"));
                    if binding.clicked() {
                        self.recording = !self.recording;
                        if self.recording {
                            ctx.send_viewport_cmd(Cmd::Focus);
                        }
                        self.shortcut_error = None;
                        ctx.request_repaint();
                    } else if binding.clicked_elsewhere() {
                        self.recording = false;
                    }
                    if self.style.hide_key != default_hide_key()
                        && ui
                            .add_enabled(self.shortcuts.is_some(), egui::Button::new("↺"))
                            .on_hover_text(i18n.t("floating.shortcut_reset"))
                            .clicked()
                    {
                        self.change_shortcut(default_hide_key());
                    }
                });
                let message = self.shortcut_error.or_else(|| {
                    if self.shortcuts.is_some() && !self.available(self.style.hide_key) {
                        Some("floating.shortcut_busy")
                    } else if [Action::GlobalPrevious, Action::GlobalNext]
                        .iter()
                        .any(|&action| {
                            self.bindings
                                .get(action, self.style.hide_key)
                                .is_some_and(|key| !self.available(key))
                        })
                    {
                        Some("floating.keys")
                    } else {
                        None
                    }
                });
                if let Some(key) = message {
                    let warning = ui.label(i18n.t(key));
                    if self.shortcut_error.is_some() {
                        warning.scroll_to_me(None);
                    }
                }
            });
    }
    fn paint(
        &mut self,
        app: &mut ReaderApp,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        at: Point,
        following: bool,
        header: bool,
    ) -> Result<Screen, String> {
        let painter = ui.painter().with_clip_rect(rect);
        let colors = self.colors();
        let size = self.style.font.min(rect.height() / 1.38);
        let key = (
            at.chapter,
            rect.size(),
            size,
            ui.ctx().pixels_per_point(),
            header,
        );
        if self.layout.as_ref().is_none_or(|l| {
            l.key.0 != at.chapter
                || (self.preview.is_none()
                    && (l.key != key || l.images_enabled != (self.style.images && !following)))
        }) {
            if self
                .layout
                .as_ref()
                .is_some_and(|l| l.images_enabled != (self.style.images && !following))
            {
                self.occurrence = 0;
                self.history.clear();
                self.pending_turn = None;
            }
            self.layout = Some(ChapterLayout::measure(
                app,
                &painter,
                at.chapter,
                rect.size(),
                size,
                header,
            )?);
        }
        let layout = self.layout.as_ref().unwrap();
        let index = layout.locate(at, self.occurrence);
        let page = &layout.pages[index];
        if self.selected_image >= page.pictures.len() {
            self.selected_image = 0;
        }
        let palette = self.style.palette();
        let alpha = 1. - palette.transparency.min(80) as f32 / 100.;
        if self.preview.is_none() {
            for slice in &page.slices {
                let ink = if let Some([r, g, b]) = palette.ink {
                    Color32::from_rgb(r, g, b)
                } else if following && slice.block == at.block {
                    colors.accent
                } else if following {
                    colors.muted
                } else {
                    colors.text
                };
                let pos = rect.min + vec2(0., slice.top);
                let clip = painter.with_clip_rect(egui::Rect::from_min_size(
                    pos,
                    vec2(rect.width(), slice.height),
                ));
                let origin = pos - vec2(0., slice.offset);
                if self.style.opacity < 200 {
                    let shadow = if egui::Rgba::from(ink).intensity() < 0.5 {
                        Color32::from_white_alpha(170)
                    } else {
                        Color32::from_black_alpha(170)
                    };
                    clip.galley_with_override_text_color(
                        origin + vec2(1., 1.),
                        slice.galley.clone(),
                        shadow.gamma_multiply(alpha),
                    );
                }
                clip.galley_with_override_text_color(
                    origin,
                    slice.galley.clone(),
                    ink.gamma_multiply(alpha),
                );
            }
        } else {
            painter.rect_filled(rect, 4., Color32::from_rgb(25, 30, 38));
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        for (n, picture) in page.pictures.iter().enumerate() {
            let dest = if self.preview.is_some() {
                if n != self.selected_image {
                    continue;
                }
                let natural = picture.rect.size();
                let scale = (rect.width() / natural.x).min(rect.height() / natural.y);
                let extent = natural * scale * self.zoom;
                let limit = ((extent - rect.size()) * 0.5).max(egui::Vec2::ZERO);
                self.pan = self.pan.clamp(-limit, limit);
                egui::Rect::from_center_size(rect.center() + self.pan, extent)
            } else {
                let dest = picture.rect.translate(rect.min.to_vec2());
                if pointer.is_some_and(|p| dest.contains(p)) {
                    self.selected_image = n;
                }
                dest
            };
            let (texture, _, failed) = reader_images::texture(
                ui,
                &picture.data,
                dest.width(),
                dest.height(),
                size,
                &Default::default(),
            );
            if let Some(texture) = texture {
                painter.image(
                    texture.id(),
                    dest,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            } else {
                let label = if failed {
                    picture
                        .alt
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(app.i18n.t("reader.image_load_failed"))
                } else {
                    "…"
                };
                painter.with_clip_rect(dest.intersect(rect)).text(
                    dest.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(size),
                    colors.muted,
                );
            }
        }
        if page.pictures.is_empty() && page.slices.is_empty() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                app.i18n.t("floating.empty"),
                egui::FontId::proportional(size),
                colors.text,
            );
        }
        let next = layout
            .pages
            .get(index + 1)
            .map(|_| layout.stop(index + 1))
            .or_else(|| {
                (at.chapter + 1 < app.total_chapters()).then_some((
                    Point {
                        chapter: at.chapter + 1,
                        ..Default::default()
                    },
                    0,
                ))
            });
        Ok(Screen {
            next,
            previous: index.checked_sub(1).map(|i| layout.stop(i)),
            timing: page.timing,
            image: !page.pictures.is_empty(),
            number: index + 1,
            total: layout.pages.len(),
        })
    }
}

impl ReaderApp {
    pub(crate) fn open_floating(&mut self, ctx: &egui::Context) {
        if self.book.is_none() || self.floating.is_some() {
            return;
        }
        let info = ctx.input(|i| i.viewport().clone());
        let fullscreen = info.fullscreen.unwrap_or(false);
        let windowed = self.keyboard.windowed.filter(|_| fullscreen);
        self.floating = Some(FloatingReader {
            original: windowed.map_or_else(|| ctx.screen_rect().size(), |w| w.size),
            position: windowed.map_or_else(|| info.outer_rect.map(|r| r.min), |w| w.position),
            maximized: windowed.map_or_else(|| info.maximized.unwrap_or(false), |w| w.maximized),
            fullscreen,
            style: FloatingStyle {
                font: self.floating_style.font.clamp(12., 34.),
                speed: self.floating_style.speed.clamp(120, 900),
                image_seconds: self.floating_style.image_seconds.clamp(1, 30),
                ..self.floating_style
            },
            layout: None,
            transition: None,
            #[cfg(target_os = "macos")]
            drawable_size: egui::Vec2::ZERO,
            #[cfg(target_os = "macos")]
            original_placement: None,
            pinned: true,
            stealth: false,
            gain: 1.,
            drawer: None,
            bindings: self.keyboard.bindings.clone(),
            shortcuts: Shortcuts::new(self.floating_style.hide_key, &self.keyboard.bindings),
            hide_press: HidePress::default(),
            recording: false,
            shortcut_error: None,
            hidden: false,
            auto_turn: None,
            history: Vec::new(),
            occurrence: 0,
            pending_turn: None,
            selected_image: 0,
            zoom: 1.,
            pan: egui::Vec2::ZERO,
            preview: None,
            last: self.reader_location(),
            wheel: 0.,
        });
        for cmd in [
            Cmd::Fullscreen(false),
            Cmd::Maximized(false),
            Cmd::Decorations(false),
            #[cfg(target_os = "macos")]
            Cmd::Transparent(true),
            Cmd::WindowLevel(egui::WindowLevel::AlwaysOnTop),
            Cmd::MinInnerSize(vec2(320., 100.)),
            Cmd::InnerSize(vec2(400., 450.)),
        ] {
            ctx.send_viewport_cmd(cmd);
        }
        self.text_selection = None;
        ctx.request_repaint();
    }

    fn restore_window(&mut self, ctx: &egui::Context, f: FloatingReader) {
        #[cfg(target_os = "macos")]
        f.restore_layer_placement();
        if let Some(sink) = &self.tts_audio_sink {
            sink.set_volume(1.);
        }
        for cmd in [
            Cmd::MousePassthrough(false),
            Cmd::WindowLevel(egui::WindowLevel::Normal),
            #[cfg(target_os = "macos")]
            Cmd::Transparent(false),
            Cmd::Decorations(true),
            Cmd::MinInnerSize(vec2(600., 400.)),
            Cmd::InnerSize(f.original),
        ] {
            ctx.send_viewport_cmd(cmd);
        }
        if let Some(pos) = f.position {
            ctx.send_viewport_cmd(Cmd::OuterPosition(pos));
        }
        if f.maximized {
            ctx.send_viewport_cmd(Cmd::Maximized(true));
        }
        if f.fullscreen {
            ctx.send_viewport_cmd(Cmd::Fullscreen(true));
        }
        self.pages_dirty = true;
        self.scroll_to_top = false;
        self.pending_restore_block = Some(self.current_block);
        self.reader_navigation.restored_locator = Some(self.reader_location());
        ctx.request_repaint();
    }

    fn floating_toggle_speech(&mut self, at: Point) {
        if !self.tts_playing {
            self.tts_start_from_position(at.chapter, at.block, at.char_offset);
        } else if !self.tts_follow_view {
            self.tts_follow_playback();
        } else {
            self.tts_toggle_pause();
        }
    }
    fn floating_speech_location(&self) -> Point {
        let mut point = Point {
            chapter: self.tts_current_chapter,
            block: self.tts_current_block,
            char_offset: self.tts_current_char,
        };
        let (Some(sink), Some(duration)) = (&self.tts_audio_sink, self.speech_duration) else {
            return point;
        };
        let Some(chapter) = self
            .book
            .as_ref()
            .and_then(|book| book.chapter(point.chapter).ok())
        else {
            return point;
        };
        if let Some(block) = chapter.blocks.get(point.block) {
            let remaining = block.scalar_len().saturating_sub(point.char_offset);
            let part = (sink.get_pos().as_secs_f32() / duration.as_secs_f32().max(0.1)).min(0.999);
            // Quantize the estimate so a playing sink does not continuously write positions.
            point.char_offset += ((remaining as f32 * part) as usize / 16) * 16;
        }
        point
    }

    fn turn_floating_page(
        &mut self,
        ctx: &egui::Context,
        floating: &mut FloatingReader,
        screen: Screen,
        mut direction: i32,
        following: bool,
    ) {
        let at = self.reader_location();
        let manual = direction != 0;
        // A pending image click may turn into a double-click. A manual turn
        // also wins if the timer expires during the same frame.
        if !manual && floating.pending_turn.is_none() {
            if let Some(turn) = &floating.auto_turn {
                let image_seconds = if screen.image {
                    floating.style.image_seconds
                } else {
                    0
                };
                let delay = Duration::from_millis(screen.timing.delay_ms(
                    floating.style.speed as i32,
                    image_seconds.into(),
                    turn.after_manual_turn,
                ));
                let remaining = delay.saturating_sub(turn.started.elapsed());
                if remaining.is_zero() {
                    direction = 1;
                } else {
                    ctx.request_repaint_after(remaining);
                }
            }
        }
        if direction != 0 && !floating.hidden {
            floating.pending_turn = None;
            floating.selected_image = 0;
            if floating.preview.is_some() {
                floating.preview(ctx);
            }
            let target = if direction > 0 {
                screen.next
            } else {
                floating.previous_stop(self, ctx, at, screen.previous)
            };
            if let Some((p, occurrence)) = target.filter(|p| *p != (at, floating.occurrence)) {
                if direction > 0 {
                    if floating.history.len() >= 128 {
                        floating.history.remove(0);
                    }
                    floating.history.push((at, floating.occurrence));
                }
                if following {
                    let paused = self.tts_paused;
                    self.tts_start_from_position(p.chapter, p.block, p.char_offset);
                    if paused && self.tts_playing {
                        self.tts_paused = true;
                    }
                }
                self.schedule_position_save_at(p.chapter, p.block, p.char_offset);
                floating.occurrence = occurrence;
                floating.last = p;
                if let Some(turn) = &mut floating.auto_turn {
                    turn.started = Instant::now();
                    turn.after_manual_turn = manual;
                }
                ctx.request_repaint();
            } else {
                floating.auto_turn = None;
            }
        }
    }

    pub(crate) fn render_floating(&mut self, ctx: &egui::Context) {
        let mut f = self.floating.take().unwrap();
        #[cfg(target_os = "macos")]
        f.sync_drawable(ctx.screen_rect().size() * ctx.pixels_per_point());
        if self.view != AppView::Reader || self.book.is_none() || self.error_msg.is_some() {
            self.restore_window(ctx, f);
            return;
        }
        let recording = f.recording;
        if recording {
            f.capture_shortcut(ctx);
        }
        let mut direction = 0;
        let mut exit = !recording && ctx.input(|i| i.key_pressed(Key::Escape));
        let local =
            if !recording && !ctx.wants_keyboard_input() && !ctx.memory(|m| m.any_popup_open()) {
                f.bindings.matching(ctx, f.style.hide_key, FLOATING)
            } else {
                None
            };
        let mut preview = local == Some(Action::Preview);
        if exit && f.hidden {
            f.set_hidden(ctx, false);
            exit = false;
        } else if exit && f.stealth {
            f.stealth = false;
            exit = false;
        } else if exit && f.drawer.is_some() {
            if let Some(drawer) = f.drawer {
                f.toggle_drawer(ctx, drawer);
            }
            exit = false;
        }
        if exit && f.preview.is_some() {
            preview = true;
            exit = false;
        }
        if f.shortcuts.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
            let now = Instant::now();
            if !recording
                && f.available(f.style.hide_key)
                && pressed_key(ctx).and_then(|(key, mods)| recorded_shortcut(key, mods))
                    == Some(f.style.hide_key)
            {
                preview = false;
                if f.hide_press.accept(now, false) {
                    f.set_hidden(ctx, !f.hidden);
                }
            }
            for event in GlobalHotKeyEvent::receiver()
                .try_iter()
                .filter(|e| e.state == HotKeyState::Pressed)
            {
                if recording {
                    // A registered combination may be delivered only as a global event.
                    f.recording = false;
                    if event.id != f.style.hide_key.id() {
                        f.shortcut_error = Some("floating.shortcut_busy");
                    }
                } else if event.id == f.style.hide_key.id() && f.available(f.style.hide_key) {
                    if f.hide_press.accept(now, true) {
                        f.set_hidden(ctx, !f.hidden);
                    }
                } else if f
                    .bindings
                    .get(Action::GlobalPrevious, f.style.hide_key)
                    .is_some_and(|key| event.id == key.id() && f.available(key))
                {
                    direction = -1;
                } else if f
                    .bindings
                    .get(Action::GlobalNext, f.style.hide_key)
                    .is_some_and(|key| event.id == key.id() && f.available(key))
                {
                    direction = 1;
                }
            }
        }
        if exit {
            self.restore_window(ctx, f);
            return;
        }
        if f.hidden {
            self.floating = Some(f);
            return;
        }
        if f.stealth {
            ctx.request_repaint_after(Duration::from_millis(40));
            if !pointer_inside(ctx) {
                // clear_color is fully transparent. Do not submit any shapes,
                // including the border, hover controls, shadow or resize handle.
                if let Some(turn) = &mut f.auto_turn {
                    turn.started = Instant::now();
                }
                self.floating = Some(f);
                return;
            }
        }
        let following = self.tts_playing && self.tts_follow_view;
        if following {
            f.auto_turn = None;
            if !self.tts_paused {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            let point = self.floating_speech_location();
            self.schedule_position_save_at(point.chapter, point.block, point.char_offset);
        }
        let at = self.reader_location();
        if at != f.last {
            f.history.clear();
            f.occurrence = 0;
            f.pending_turn = None;
            f.last = at;
            if f.preview.is_some() {
                f.preview(ctx);
            }
        }
        let mut auto = false;
        let DrawerGeometry {
            rect,
            extra,
            visible: visible_drawer,
        } = f.drawer_geometry(ctx);
        let hover = ctx.input(|i| {
            i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) || i.pointer.any_down()
        });
        let header = rect.height() - extra >= 166.;
        let controls = visible_drawer.is_some()
            || rect.height() - extra >= 138.
            || hover
            || ctx.memory(|m| m.any_popup_open());
        let colors = f.colors();
        let frame = egui::Frame::NONE
            .fill(Color32::from_rgba_unmultiplied(
                colors.base.r(),
                colors.base.g(),
                colors.base.b(),
                f.style.opacity,
            ))
            .stroke(egui::Stroke::new(
                1_f32,
                colors.muted.gamma_multiply(f.style.opacity as f32 / 1200.),
            ))
            .corner_radius(18);
        let panel = egui::CentralPanel::default().frame(egui::Frame::NONE);
        let panel_response = panel.show(ctx, |ui| -> Result<Screen, String> {
            use super::design::{paint_icon, Icon};
            ui.set_clip_rect(rect);
            let p = ui.painter().clone();
            p.add(frame.paint(rect.shrink(frame.stroke.width)));
            let left = rect.left();
            let right = rect.right();
            let bottom = rect.bottom();
            let x = rect.center().x;
            let y = bottom - 29.;
            let pos = egui::pos2;
            let body = egui::Rect::from_min_max(
                pos(left + 20., rect.top() + if header { 46. } else { 6. }),
                pos(
                    right - 20.,
                    bottom - if controls { 58. + extra } else { 6. },
                ),
            );
            let book = self.book.as_ref().unwrap();
            let chapter = book.chapter(at.chapter).ok();
            let title = chapter
                .as_ref()
                .map(|c| c.title.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&book.title);
            let close_x = right - 27.;
            let pin_x = close_x - 34.;
            let eye_x = pin_x - 34.;
            let buttons_left = eye_x - 16.;
            let hit = |id, center, tip: &str| {
                let r = egui::Rect::from_center_size(center, vec2(32., 32.));
                let response = ui
                    .interact(r, ui.id().with(id), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tip);
                if response.hovered() {
                    p.circle_filled(center, 16., colors.accent.gamma_multiply(0.16));
                }
                response
            };
            let icon = |id, center, shape, tip: &str, active| {
                let response = hit(id, center, tip);
                if active && !response.hovered() {
                    p.circle_filled(center, 14., colors.accent.gamma_multiply(0.12));
                }
                paint_icon(
                    &p,
                    response.rect,
                    shape,
                    if active || response.hovered() {
                        colors.accent
                    } else {
                        colors.muted
                    },
                );
                response
            };
            if header {
                let cy = rect.top() + 23.;
                let book_icon = egui::Rect::from_center_size(pos(left + 27., cy), vec2(24., 24.));
                paint_icon(&p, book_icon, Icon::Book, colors.accent);
                let counter = p.text(
                    pos(buttons_left - 10., cy),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:02}  /  {:02}", at.chapter + 1, self.total_chapters()),
                    egui::FontId::proportional(13.),
                    colors.muted,
                );
                let title_x = left + 45.;
                let available = (counter.left() - 10. - title_x).max(0.);
                let label = |text| {
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        text,
                        egui::FontId::proportional(13.5),
                        colors.accent,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(available);
                    p.layout_job(job)
                };
                let caption = (book.title != title)
                    .then(|| label(format!("{}   /   {}", book.title, title)))
                    .filter(|g| !g.elided)
                    .unwrap_or_else(|| label(title.to_owned()));
                p.galley(
                    pos(title_x, cy - caption.size().y / 2.),
                    caption,
                    colors.accent,
                );

                let stealth_tip = format!(
                    "{}\n{}",
                    self.i18n.t(if f.stealth {
                        "floating.stealth_off"
                    } else {
                        "floating.stealth"
                    }),
                    self.i18n.t("floating.stealth_hint")
                );
                if icon(
                    "stealth",
                    pos(eye_x, cy),
                    Icon::Eye { hidden: f.stealth },
                    &stealth_tip,
                    f.stealth,
                )
                .clicked()
                {
                    f.stealth = !f.stealth;
                }
                if icon(
                    "pin",
                    pos(pin_x, cy),
                    Icon::Pin { pinned: f.pinned },
                    self.i18n.t(if f.pinned {
                        "floating.unpin"
                    } else {
                        "floating.pin"
                    }),
                    f.pinned,
                )
                .clicked()
                {
                    f.pinned = !f.pinned;
                    f.sync_pin(ctx);
                }
                exit |= icon(
                    "exit",
                    pos(close_x, cy),
                    Icon::Close,
                    self.i18n.t("floating.exit"),
                    false,
                )
                .clicked();
            }
            let page = f.paint(self, ui, body, at, following, header)?;
            let image = page.image;
            let drag_area = body;
            if header {
                let strip = egui::Rect::from_min_max(
                    pos(body.left(), rect.top() + 2.),
                    pos(buttons_left, body.top()),
                );
                if ui
                    .interact(strip, ui.id().with("title_bar"), egui::Sense::drag())
                    .drag_started()
                {
                    ctx.send_viewport_cmd(Cmd::StartDrag);
                }
            }
            let drag = ui.interact(
                drag_area,
                ui.id().with("move"),
                egui::Sense::click_and_drag(),
            );
            if f.preview.is_some() {
                if drag.dragged() {
                    f.pan += drag.drag_delta();
                    ctx.request_repaint();
                }
                if drag.hovered() {
                    let zoom = ctx.input(|i| (i.raw_scroll_delta.y * 0.004).exp() * i.zoom_delta());
                    if zoom != 1. {
                        f.zoom = (f.zoom * zoom).clamp(1., 8.);
                        ctx.request_repaint();
                    }
                }
            } else if drag.drag_started() {
                ctx.send_viewport_cmd(Cmd::StartDrag);
            }
            if drag.double_clicked() && image {
                preview = true;
            } else if drag.clicked() && f.preview.is_none() {
                if let Some(pointer) = drag.interact_pointer_pos() {
                    let step = if pointer.x < x { -1 } else { 1 };
                    if image {
                        let wait = Duration::from_secs_f64(
                            ctx.options(|o| o.input_options.max_double_click_delay),
                        );
                        f.pending_turn = Some((Instant::now() + wait, step));
                        ctx.request_repaint_after(wait);
                    } else {
                        direction = step;
                    }
                }
            }
            if controls {
                let track = egui::Rect::from_min_size(
                    pos(body.left(), bottom - 55. - extra),
                    vec2(body.width(), 5.),
                );
                let (number, total) = (page.number, page.total);
                let ratio = number as f32 / total as f32;
                let shown = ctx.animate_value_with_time(
                    ui.id().with(("chapter_progress", at.chapter, total)),
                    ratio,
                    if following || f.auto_turn.is_some() {
                        0.42
                    } else {
                        0.16
                    },
                );
                let slot = if f.style.light() {
                    Color32::from_rgb(86, 102, 110)
                } else {
                    Color32::from_rgb(65, 84, 96)
                };
                let fill = if f.style.light() {
                    Color32::from_rgb(8, 169, 136)
                } else {
                    colors.accent
                };
                p.rect_filled(track, 3., slot);
                p.rect_filled(
                    egui::Rect::from_min_size(
                        track.min,
                        vec2((track.width() * shown).max(2.), track.height()),
                    ),
                    3.,
                    fill,
                );
                ui.interact(
                    track.expand2(vec2(0., 3.)),
                    ui.id().with("chapter_position"),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!("{number} / {total}"));
                let action = |id, center, width, tip: &str| {
                    let r = egui::Rect::from_center_size(center, vec2(width, 34.));
                    let response = ui
                        .interact(r, ui.id().with(id), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    if response.hovered() {
                        p.rect_filled(r, 14., colors.accent.gamma_multiply(0.14));
                    }
                    response
                };
                let button = |key, cx, symbol, active| {
                    let r = action(key, pos(cx, y), 34., self.i18n.t(key));
                    paint_icon(
                        &p,
                        r.rect,
                        symbol,
                        if active || r.hovered() {
                            colors.accent
                        } else {
                            colors.muted
                        },
                    );
                    r
                };
                if button(
                    "floating.theme",
                    left + 27.,
                    if f.style.paper { Icon::Moon } else { Icon::Sun },
                    false,
                )
                .clicked()
                {
                    f.style.paper = !f.style.paper;
                }
                if !header {
                    exit |= button("floating.exit", right - 27., Icon::Close, false).clicked();
                }
                let listen_x = if following { x } else { x + 30. };
                let listen_open = f.drawer == Some(Drawer::Speech);
                let label_font = egui::FontId::proportional(13.);
                if !following {
                    let active = f.auto_turn.is_some();
                    let title = self.i18n.t(if active {
                        "floating.auto_stop"
                    } else {
                        "floating.auto"
                    });
                    let cx = (x - 66.).max(left + 94.);
                    let width = (rect.width() - 226.).clamp(88., 100.);
                    let response = action("timed", pos(cx, y), width, title);
                    auto = response.clicked();
                    p.rect_filled(
                        response.rect.shrink2(vec2(0., 2.)),
                        15.,
                        colors
                            .accent
                            .gamma_multiply(if active { 0.23 } else { 0.09 }),
                    );
                    p.text(
                        pos(cx, y),
                        egui::Align2::CENTER_CENTER,
                        title,
                        egui::FontId::proportional(if width < 100. { 12. } else { 13. }),
                        if active { colors.accent } else { colors.text },
                    );
                }
                let listen = action(
                    "listen",
                    pos(listen_x, y),
                    82.,
                    self.i18n.t("floating.captions"),
                );
                let ink = if listen_open || following {
                    colors.accent
                } else {
                    colors.text
                };
                let d = 1.
                    - 2. * ctx.animate_bool_with_time(
                        ui.id().with("listen_arrow"),
                        listen_open,
                        0.16,
                    );
                p.add(egui::Shape::line(
                    vec![
                        pos(listen_x - 28., y + 2. * d),
                        pos(listen_x - 23., y - 3. * d),
                        pos(listen_x - 18., y + 2. * d),
                    ],
                    egui::Stroke::new(1.7_f32, ink),
                ));
                p.text(
                    pos(listen_x + 8., y),
                    egui::Align2::CENTER_CENTER,
                    self.i18n.t("floating.listen"),
                    label_font.clone(),
                    ink,
                );
                if following {
                    p.circle_filled(pos(listen_x + 35., y), 2.5, colors.accent);
                }
                let mut toggle = listen.clicked().then_some(Drawer::Speech);
                if image {
                    let cx = if header { right - 67. } else { right - 102. };
                    if cx > listen_x + 58. {
                        let r = action("image", pos(cx, y), 34., self.i18n.t("floating.preview"));
                        let b = r.rect.shrink(8.);
                        let stroke = egui::Stroke::new(1.5_f32, colors.muted);
                        p.rect_stroke(b, 3., stroke, egui::StrokeKind::Inside);
                        p.circle_filled(pos(cx + 3., y - 4.), 1.7, colors.muted);
                        p.add(egui::Shape::line(
                            vec![
                                pos(cx - 8., y + 5.),
                                pos(cx - 2., y - 1.),
                                pos(cx + 7., y + 7.),
                            ],
                            stroke,
                        ));
                        preview |= r.clicked();
                    }
                }
                if button(
                    "floating.settings",
                    right - if header { 27. } else { 64. },
                    Icon::Settings,
                    f.drawer == Some(Drawer::Settings),
                )
                .clicked()
                {
                    toggle = Some(Drawer::Settings);
                }
                if let Some(drawer) = visible_drawer.filter(|_| extra > 12.) {
                    let mut region = egui::Rect::from_min_max(
                        pos(left + 14., bottom - 50. - extra),
                        pos(right - 14., bottom - 50.),
                    );
                    p.line_segment(
                        [region.left_bottom(), region.right_bottom()],
                        egui::Stroke::new(1_f32, colors.muted.gamma_multiply(0.2)),
                    );
                    let reveal = (extra / drawer.height()).min(1.);
                    region.max.y = region.max.y.min(region.min.y + drawer.height());
                    let mut p = p.with_clip_rect(region);
                    p.multiply_opacity(reveal);
                    match drawer {
                        Drawer::Settings => {
                            // Keep the scroll area and slider layout fixed throughout the reveal.
                            let mut content = region;
                            if f.transition.is_some() {
                                content.set_height(drawer.height());
                                content = content.translate(vec2(0., -14. * (1. - reveal)));
                            }
                            ui.scope_builder(
                                egui::UiBuilder::new().max_rect(content.shrink(6.)),
                                |ui| {
                                    ui.set_clip_rect(region);
                                    ui.multiply_opacity(reveal);
                                    ui.style_mut().visuals = if f.style.light() {
                                        egui::Visuals::light()
                                    } else {
                                        egui::Visuals::dark()
                                    };
                                    ui.visuals_mut().override_text_color = Some(colors.text);
                                    f.settings(ui, &self.i18n, header);
                                },
                            );
                        }
                        Drawer::Speech if extra >= 36. => {
                            let cy = region.center().y;
                            let cx = left + 73.;
                            let mut skip = 0;
                            for (sign, key) in
                                [(-1, "tts.previous_paragraph"), (1, "tts.next_paragraph")]
                            {
                                let dir = sign as f32;
                                let px = cx + 40. * dir;
                                let r = action(key, pos(px, cy), 34., self.i18n.t(key));
                                if r.clicked() && following {
                                    skip = sign;
                                }
                                let stroke = egui::Stroke::new(
                                    1.8_f32,
                                    if following {
                                        colors.text
                                    } else {
                                        colors.muted.gamma_multiply(0.38)
                                    },
                                );
                                p.add(egui::Shape::line(
                                    vec![
                                        pos(px - dir * 4., cy - 6.),
                                        pos(px + dir * 2., cy),
                                        pos(px - dir * 4., cy + 6.),
                                    ],
                                    stroke,
                                ));
                                p.line_segment(
                                    [pos(px + dir * 5., cy - 6.), pos(px + dir * 5., cy + 6.)],
                                    stroke,
                                );
                            }
                            let running = following && !self.tts_paused;
                            let play = action(
                                "speech",
                                pos(cx, cy),
                                34.,
                                self.i18n.t(if running {
                                    "tts.pause_reading"
                                } else if following {
                                    "tts.resume_reading"
                                } else {
                                    "tts.start_reading"
                                }),
                            );
                            p.circle_filled(pos(cx, cy), 17., colors.accent);
                            if running {
                                for dx in [-3., 3.] {
                                    p.rect_filled(
                                        egui::Rect::from_center_size(
                                            pos(cx + dx, cy),
                                            vec2(3., 13.),
                                        ),
                                        1.,
                                        colors.base,
                                    );
                                }
                            } else {
                                p.add(egui::Shape::convex_polygon(
                                    vec![
                                        pos(cx - 4., cy - 7.),
                                        pos(cx + 8., cy),
                                        pos(cx - 4., cy + 7.),
                                    ],
                                    colors.base,
                                    egui::Stroke::NONE,
                                ));
                            }
                            let stop = action(
                                "stop",
                                pos(cx + 76., cy),
                                32.,
                                self.i18n.t("tts.stop_reading"),
                            );
                            p.rect_filled(
                                egui::Rect::from_center_size(stop.rect.center(), vec2(12., 12.)),
                                2.,
                                if following {
                                    colors.muted
                                } else {
                                    colors.muted.gamma_multiply(0.35)
                                },
                            );
                            let volume = egui::Rect::from_min_max(
                                pos(left + 170., cy - 16.),
                                pos(right - 18., cy + 16.),
                            );
                            paint_icon(
                                &p,
                                egui::Rect::from_center_size(
                                    pos(volume.left() + 14., cy),
                                    vec2(24., 24.),
                                ),
                                Icon::Audio,
                                colors.muted,
                            );
                            let slider = egui::Rect::from_min_max(
                                volume.min + vec2(34., 0.),
                                volume.max - vec2(6., 0.),
                            );
                            let gain = ui
                                .interact(
                                    slider.expand2(vec2(5., 0.)),
                                    ui.id().with("gain"),
                                    egui::Sense::click_and_drag(),
                                )
                                .on_hover_text(self.i18n.t("tts.volume"));
                            if let Some(pointer) = gain.interact_pointer_pos() {
                                f.gain =
                                    ((pointer.x - slider.left()) / slider.width()).clamp(0., 1.);
                                if let Some(sink) = &self.tts_audio_sink {
                                    sink.set_volume(f.gain);
                                }
                            }
                            let start = slider.left_center();
                            let knob = start + vec2(slider.width() * f.gain, 0.);
                            p.line_segment(
                                [start, slider.right_center()],
                                egui::Stroke::new(3_f32, colors.muted.gamma_multiply(0.3)),
                            );
                            p.line_segment([start, knob], egui::Stroke::new(3_f32, colors.accent));
                            p.circle_filled(knob, 6., colors.accent);
                            if play.clicked() {
                                f.auto_turn = None;
                                self.floating_toggle_speech(at);
                            }
                            if following && stop.clicked() {
                                self.tts_stop_playback();
                            }
                            if skip != 0 {
                                self.floating_skip_speech(skip);
                            }
                        }
                        Drawer::Speech => {}
                    }
                }
                if let Some(requested) = toggle {
                    f.toggle_drawer(ctx, requested);
                }
            }
            if hover && f.transition.is_none() {
                f.resize_handles(ui, rect);
            }
            Ok(page)
        });
        let screen = match panel_response.inner {
            Ok(screen) => screen,
            Err(error) => {
                self.error_msg = Some(error);
                self.restore_window(ctx, f);
                return;
            }
        };
        self.floating_style = f.style;
        let menu_open = ctx.memory(|m| m.any_popup_open())
            || f.drawer.is_some()
                && ctx.input(|i| {
                    i.pointer
                        .hover_pos()
                        .is_some_and(|p| p.y >= rect.bottom() - 54. - extra)
                });
        ctx.input(|i| {
            if !recording && !menu_open {
                match local {
                    Some(Action::FloatPrevious | Action::PageUp) => direction = -1,
                    Some(Action::FloatNext | Action::PageDown) => direction = 1,
                    Some(Action::Auto) => auto = true,
                    _ => {}
                }
                if !i.modifiers.is_none() {
                    return;
                }
                if f.preview.is_some() {
                    return;
                }
                f.wheel += i.raw_scroll_delta.y;
                if f.wheel.abs() >= 22. {
                    direction = if f.wheel < 0. { 1 } else { -1 };
                    f.wheel = 0.;
                }
            }
        });
        if exit {
            self.restore_window(ctx, f);
            return;
        }
        if let Some((deadline, step)) = f.pending_turn {
            if Instant::now() >= deadline {
                direction = step;
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
        if preview && (screen.image || f.preview.is_some()) {
            direction = 0;
            f.preview(ctx);
            f.auto_turn = None;
        }
        if auto && following {
            self.floating_toggle_speech(at);
        } else if auto {
            f.auto_turn = f.auto_turn.is_none().then(|| AutoTurn {
                started: Instant::now(),
                after_manual_turn: false,
            });
        }
        self.turn_floating_page(ctx, &mut f, screen, direction, following);
        self.floating = Some(f);
    }
}

#[cfg(test)]
mod tests;
