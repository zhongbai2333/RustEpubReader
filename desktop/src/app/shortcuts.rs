//! Desktop keyboard dispatch. Native fullscreen is owned by the window manager.
mod bindings;
mod editor;
#[cfg(test)]
mod tests;
use super::{AppView, ReaderApp};
pub(crate) use bindings::*;
use eframe::egui;
use Action::*;

#[derive(Clone, Copy)]
pub(crate) struct WindowPlacement {
    pub(crate) size: egui::Vec2,
    pub(crate) position: Option<egui::Pos2>,
    pub(crate) maximized: bool,
}

#[derive(Default)]
pub(crate) struct Keyboard {
    pub(crate) bindings: Bindings,
    pub(super) fullscreen_seen: bool,
    fullscreen: bool,
    pub(crate) windowed: Option<WindowPlacement>,
    hint_until: f64,
    pub(crate) focus_search: bool,
    editor: Option<editor::Editor>,
}

impl ReaderApp {
    // Both note editors consume the chord before the multiline widget inserts a newline.
    pub(crate) fn note_save_pressed(&self, ctx: &egui::Context, editor: egui::Id) -> bool {
        if self.keyboard.editor.is_some()
            || !ctx.memory(|m| {
                m.has_focus(editor) && !m.any_popup_open() && m.top_modal_layer().is_none()
            })
        {
            return false;
        }
        let Some(binding) = self
            .keyboard
            .bindings
            .get(SaveNote, self.floating_style.hide_key)
        else {
            return false;
        };
        ctx.input_mut(|i| {
            let mut submit = false;
            if i.focused {
                i.events.retain(|event| {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        modifiers,
                        pressed: true,
                        repeat,
                        ..
                    } = event
                    {
                        if hotkey(physical_key.unwrap_or(*key), *modifiers) == Some(binding) {
                            submit |= !repeat;
                            return false;
                        }
                    }
                    true
                });
            }
            submit
        })
    }

    pub(crate) fn shortcut_label_for(&self, action: Action) -> Option<String> {
        self.keyboard
            .bindings
            .get(action, self.floating_style.hide_key)
            .map(shortcut_label)
    }

    pub(crate) fn fullscreen_label(&self) -> String {
        let label = self.i18n.t(if self.keyboard.fullscreen {
            "keys.exit_fullscreen"
        } else {
            "keys.fullscreen"
        });
        match self.shortcut_label_for(Fullscreen) {
            Some(key) => format!("{label}  ·  {key}"),
            None => label.to_owned(),
        }
    }

    pub(crate) fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        // winit saves the window placement (including maximized state). Sending a
        // second size/position command here would overwrite the native restore.
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!self.keyboard.fullscreen));
        ctx.request_repaint();
    }

    fn observe_fullscreen(&mut self, ctx: &egui::Context) {
        let (fullscreen, now) = ctx.input(|i| (i.viewport().fullscreen.unwrap_or(false), i.time));
        // Floating mode temporarily leaves fullscreen and resizes the same native
        // window. Restore the last windowed geometry before re-entering fullscreen.
        if !fullscreen {
            self.keyboard.windowed = Some(ctx.input(|i| WindowPlacement {
                size: i.screen_rect().size(),
                position: i.viewport().outer_rect.map(|r| r.min),
                maximized: i.viewport().maximized.unwrap_or(false),
            }));
        }
        if self.keyboard.fullscreen == fullscreen {
            return;
        }
        self.keyboard.fullscreen = fullscreen;
        if fullscreen {
            self.reader_chrome.hide();
            if !self.keyboard.fullscreen_seen {
                self.keyboard.fullscreen_seen = true;
                self.keyboard.hint_until = now + 3.;
            }
        } else {
            self.keyboard.hint_until = 0.;
            if self.view == AppView::Reader {
                self.reader_chrome.reveal(now);
            }
        }
    }

    pub(super) fn render_keyboard_ui(&mut self, ctx: &egui::Context) {
        if self.keyboard.editor.is_some() {
            self.render_shortcut_editor(ctx);
            return;
        }
        let remaining = self.keyboard.hint_until - ctx.input(|i| i.time);
        if remaining > 0. && self.keyboard.fullscreen {
            let hint = match self.shortcut_label_for(Fullscreen) {
                Some(key) => self.i18n.tf1("keys.exit_hint", &key),
                None => self.i18n.t("keys.esc_hint").to_owned(),
            };
            egui::Area::new(egui::Id::new("fullscreen_hint"))
                .order(egui::Order::Tooltip)
                .anchor(egui::Align2::CENTER_TOP, [0., 28.])
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style())
                        .corner_radius(14)
                        .inner_margin(12)
                        .show(ui, |ui| ui.label(hint));
                });
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining));
        }
    }

    fn keyboard_blocked(&self) -> bool {
        self.floating.is_some()
            || self.show_reader_introduction
            || self.show_sharing_panel
            || self.show_review_panel
            || self.show_csc_settings
            || self.show_stats
            || self.show_export_dialog
            || self.show_language
            || self.show_about
            || self.show_update_dialog
            || self.show_appearance_linkage
            || self.show_csc_contribute_dialog
            || self.confirm_display_reset
            || self.show_feedback_github_prompt
            || self.backup.show
            || self.book_share.receive
            || self.library_confirm_delete
            || self.library_archive_delete.is_some()
            || self.pairing_dialog_peer.is_some()
            || self.pending_book_open.is_some()
            || self.book_presentation.is_active()
            || self.txt_import.is_some()
            || self.rename_book.is_some()
            || self.reading_service.is_some()
            || self.error_msg.is_some()
            || self.csc_popup.is_some()
            || self.csc_custom_replace_active
            || self.clicked_highlight_id.is_some()
    }

    fn escape(&mut self, ctx: &egui::Context) {
        // Modals, popup menus, page drags and dialogs with cleanup own Esc themselves.
        if self.page_curl.busy()
            || self.show_export_dialog
            || self.show_review_panel
            || self.book_share.receive
            || self.book_presentation.is_active()
        {
            return;
        }
        if self.error_msg.is_some() {
            self.error_msg = None;
        } else if self.show_about {
            self.show_about = false;
        } else if self.show_stats {
            self.show_stats = false;
        } else if self.show_language {
            self.show_language = false;
        } else if self.show_appearance_linkage {
            self.show_appearance_linkage = false;
        } else if self.show_csc_settings {
            self.show_csc_settings = false;
        } else if self.reading_service.is_some() {
            self.reading_service = None;
        } else if self.csc_popup.is_some() {
            self.csc_popup = None;
        } else if self.clicked_highlight_id.is_some() {
            self.clicked_highlight_id = None;
        } else if self.text_selection.is_some() {
            self.text_selection = None;
            self.csc_custom_replace_active = false;
        } else if self.keyboard_blocked() {
            return;
        } else if self.show_search {
            self.show_search = false;
        } else if self.show_annotations {
            self.show_annotations = false;
        } else if self.show_settings {
            self.show_settings = false;
        } else if self.keyboard.fullscreen {
            self.toggle_fullscreen(ctx);
        } else {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }

    pub(super) fn handle_reader_shortcuts(&mut self, ctx: &egui::Context) {
        self.observe_fullscreen(ctx);
        if self.keyboard.editor.is_some() {
            self.capture_binding(ctx);
            return;
        }
        if !ctx.input(|i| i.focused)
            || ctx.memory(|m| m.any_popup_open() || m.top_modal_layer().is_some())
        {
            return;
        }
        let escape = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
            })
        });
        if escape {
            if !ctx.wants_keyboard_input() {
                self.escape(ctx);
            }
            return;
        }
        if self.keyboard_blocked() {
            return;
        }
        let hide = self.floating_style.hide_key;
        let action = self
            .keyboard
            .bindings
            .matching(ctx, hide, MAIN)
            .or_else(|| {
                if self.view == AppView::Reader {
                    self.keyboard.bindings.matching(ctx, hide, READING)
                } else {
                    None
                }
            });
        let Some(action) = action else { return };
        if ctx.wants_keyboard_input()
            && !(action == Fullscreen
                && self.keyboard.bindings.get(action, hide) == Some(Fullscreen.default_key()))
        {
            return;
        }
        match action {
            Fullscreen => self.toggle_fullscreen(ctx),
            Configure => self.open_shortcut_editor(),
            Open => self.open_file_dialog(),
            Search if self.view != AppView::Sync => {
                if self.view == AppView::Reader {
                    self.reader_menu_action(ctx, "search");
                }
                self.keyboard.focus_search = true;
            }
            Stats => self.open_reading_stats(self.view == AppView::Reader),
            Previous | Next if !self.scroll_mode => self.turn_reader_page(action == Next),
            Previous | PrevChapter => self.prev_chapter(),
            Next | NextChapter => self.next_chapter(),
            Toolbar => self.reader_chrome.reveal(ctx.input(|i| i.time)),
            Contents => self.reader_menu_action(ctx, "toc"),
            Bookmark => self.toggle_bookmark(),
            Notes if self.show_annotations => self.show_annotations = false,
            Notes => self.reader_menu_action(ctx, "annotations"),
            Appearance if self.show_settings => self.show_settings = false,
            Appearance => self.reader_menu_action(ctx, "settings"),
            Speech => self.show_tts_panel = !self.show_tts_panel,
            Night => self.toggle_reader_day_night(),
            Float => self.open_floating(ctx),
            Library => self.return_to_library(ctx),
            _ => {}
        }
        ctx.request_repaint();
    }
}
