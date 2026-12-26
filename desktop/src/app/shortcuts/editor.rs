use super::*;
use crate::ui::design;
use global_hotkey::hotkey::HotKey;

#[derive(Default)]
pub(super) struct Editor {
    group: usize,
    recording: Option<Action>,
    error: Option<String>,
    confirming: bool,
}

impl ReaderApp {
    pub(crate) fn open_shortcut_editor(&mut self) {
        self.keyboard.editor = Some(Editor::default());
    }

    fn assign_binding(&mut self, editor: &mut Editor, action: Action, key: Option<HotKey>) {
        editor.recording = None;
        editor.error =
            match self
                .keyboard
                .bindings
                .set(action, key, &mut self.floating_style.hide_key)
            {
                Ok(()) => None,
                Err(Some(other)) => {
                    Some(self.i18n.tf1("keys.conflict", self.i18n.t(other.label())))
                }
                Err(None) => Some(
                    self.i18n
                        .t(if action == SaveNote {
                            "keys.note_hint"
                        } else if matches!(action, Hide | GlobalPrevious | GlobalNext) {
                            "floating.shortcut_invalid"
                        } else {
                            "keys.invalid"
                        })
                        .to_owned(),
                ),
            };
    }

    pub(super) fn capture_binding(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.keyboard.editor.take() else {
            return;
        };
        if let Some(action) = editor.recording {
            let pressed = ctx.input_mut(|i| {
                let mut pressed = None;
                i.events.retain(|event| match event {
                    egui::Event::Key {
                        key,
                        physical_key,
                        modifiers,
                        pressed: true,
                        repeat,
                        ..
                    } => {
                        if !repeat && pressed.is_none() {
                            pressed = Some((physical_key.unwrap_or(*key), *modifiers));
                        }
                        false
                    }
                    egui::Event::Text(_) => false,
                    egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => {
                        editor.recording = None;
                        editor.error = Some(self.i18n.t("keys.reserved").to_owned());
                        false
                    }
                    _ => true,
                });
                pressed
            });
            if !ctx.input(|i| i.focused) || matches!(pressed, Some((egui::Key::Escape, _))) {
                editor.recording = None;
            } else if let Some((key, mods)) = pressed {
                if let Some(candidate) = hotkey(key, mods) {
                    self.assign_binding(&mut editor, action, Some(candidate));
                } else {
                    editor.recording = None;
                    editor.error = Some(self.i18n.t("keys.invalid").to_owned());
                }
            }
        }
        self.keyboard.editor = Some(editor);
    }

    pub(super) fn render_shortcut_editor(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.keyboard.editor.take() else {
            return;
        };
        let mut close = false;
        let frame = egui::Frame::popup(&ctx.style())
            .inner_margin(18)
            .corner_radius(16);
        let response = egui::Modal::new(egui::Id::new("shortcut_editor"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 72.).clamp(360., 550.));
                ui.spacing_mut().interact_size.y = 28.;
                ui.horizontal(|ui| {
                    ui.heading(self.i18n.t("keys.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = design::close_button(ui, self.i18n.t("settings.close")).clicked();
                    });
                });
                ui.add_space(6.);
                let groups = [
                    ("keys.general", MAIN),
                    ("keys.reading", READING),
                    ("floating.title", FLOATING),
                ];
                ui.horizontal(|ui| {
                    for (index, (title, _)) in groups.iter().enumerate() {
                        if ui
                            .selectable_value(&mut editor.group, index, self.i18n.t(title))
                            .clicked()
                        {
                            editor = Editor {
                                group: index,
                                ..Default::default()
                            };
                        }
                    }
                });
                ui.add_space(4.);
                if let Some(error) = &editor.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                } else {
                    ui.weak(self.i18n.t(if editor.group == 2 {
                        "keys.global_hint"
                    } else {
                        "keys.hint"
                    }));
                }
                ui.separator();
                let height = (ctx.screen_rect().height() - 248.)
                    .clamp(104., 390.)
                    .min(43. * groups[editor.group].1.len() as f32);
                egui::ScrollArea::vertical()
                    .id_salt(("key_list", editor.group))
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_height(height);
                        for &action in groups[editor.group].1 {
                            let value = self
                                .keyboard
                                .bindings
                                .get(action, self.floating_style.hide_key);
                            let recording = editor.recording == Some(action);
                            let label = if recording {
                                self.i18n.t("floating.shortcut_wait").to_owned()
                            } else {
                                value
                                    .map(shortcut_label)
                                    .unwrap_or_else(|| self.i18n.t("keys.unset").to_owned())
                            };
                            ui.push_id(action.label(), |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.;
                                    let width = ui.available_width();
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(width - 274., 35.),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.set_width(width - 274.);
                                            ui.add(
                                                egui::Label::new(self.i18n.t(action.label()))
                                                    .truncate(),
                                            );
                                        },
                                    );
                                    let button = ui
                                        .add_sized(
                                            [166., 30.],
                                            egui::Button::new(&label).selected(recording),
                                        )
                                        .on_hover_text(self.i18n.t("floating.shortcut_hint"));
                                    if button.clicked() {
                                        button.surrender_focus();
                                        editor.recording = (!recording).then_some(action);
                                        editor.confirming = false;
                                        editor.error = None;
                                    }
                                    if ui
                                        .add_enabled(
                                            action != Hide && value.is_some(),
                                            egui::Button::new("×").min_size(egui::vec2(32., 28.)),
                                        )
                                        .on_hover_text(self.i18n.t(if action == Hide {
                                            "keys.required"
                                        } else {
                                            "keys.clear"
                                        }))
                                        .clicked()
                                    {
                                        self.assign_binding(&mut editor, action, None);
                                    }
                                    if ui
                                        .add_enabled(
                                            value != Some(action.default_key()),
                                            egui::Button::new("↺").min_size(egui::vec2(32., 28.)),
                                        )
                                        .on_hover_text(self.i18n.tf1(
                                            "keys.reset",
                                            &shortcut_label(action.default_key()),
                                        ))
                                        .clicked()
                                    {
                                        self.assign_binding(
                                            &mut editor,
                                            action,
                                            Some(action.default_key()),
                                        );
                                    }
                                });
                            });
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if editor.confirming {
                        ui.label(self.i18n.t("keys.confirm"));
                        if ui.button(self.i18n.t("common.cancel")).clicked() {
                            editor.confirming = false;
                        }
                        if ui.button(self.i18n.t("settings.reset_confirm")).clicked() {
                            self.keyboard.bindings = Bindings::default();
                            self.floating_style.hide_key = Hide.default_key();
                            editor = Editor {
                                group: editor.group,
                                ..Default::default()
                            };
                        }
                    } else {
                        if ui.button(self.i18n.t("keys.reset_all")).clicked() {
                            editor.recording = None;
                            editor.error = None;
                            editor.confirming = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close |= ui.button(self.i18n.t("settings.close")).clicked();
                        });
                    }
                });
            });
        if !close && !response.should_close() {
            self.keyboard.editor = Some(editor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Key;

    #[test]
    fn recording_consumes_keys_and_rejects_conflicts_without_losing_the_old_binding() {
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
        let dir = tempfile::tempdir().unwrap();
        let mut app = ReaderApp::from_data_dir(dir.path().to_string_lossy().into_owned());
        let ctx = egui::Context::default();
        app.open_shortcut_editor();
        for (key, expected_error) in [(Key::F8, false), (Key::F6, true), (Key::Escape, false)] {
            let editor = app.keyboard.editor.as_mut().unwrap();
            editor.recording = Some(Fullscreen);
            editor.error = None;
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                app.handle_reader_shortcuts(ctx);
                app.render_keyboard_ui(ctx);
            });
            assert!(!output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Fullscreen(_))));
            let editor = app.keyboard.editor.as_ref().unwrap();
            assert!(editor.recording.is_none());
            assert_eq!(editor.error.is_some(), expected_error);
            assert_eq!(app.shortcut_label_for(Fullscreen).as_deref(), Some("F8"));
        }
    }
}
