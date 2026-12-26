use super::*;
fn app() -> (tempfile::TempDir, ReaderApp) {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let directory = tempfile::tempdir().unwrap();
    let mut app = ReaderApp::from_data_dir(directory.path().to_string_lossy().into_owned());
    app.view = AppView::Reader;
    app.reader_introduction_seen = true;
    app.show_reader_introduction = false;
    app.reader_page_animation = "None".into();
    app.is_dual_column = false;
    app.scroll_mode = false;
    app.total_pages = 4;
    app.current_page = 1;
    (directory, app)
}
fn key(app: &mut ReaderApp, ctx: &egui::Context, key: egui::Key) {
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| app.handle_reader_shortcuts(ctx),
    );
}
#[test]
fn page_arrows_dispatch_and_return_through_the_real_reader_actions() {
    let (_root, mut app) = app();
    let ctx = egui::Context::default();
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 2);
    key(&mut app, &ctx, egui::Key::ArrowLeft);
    assert_eq!(app.current_page, 1);
}
#[test]
fn scroll_arrows_move_between_actual_lazy_chapters() {
    let (_root, mut app) = app();
    let ctx = egui::Context::default();
    app.book = Some(
        reader_core::epub::EpubBook::open_lazy(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../core/tests/fixtures/native-reading-modes.epub"
        ))
        .unwrap(),
    );
    assert!(app.total_chapters() > 2);
    app.current_chapter = 1;
    app.scroll_mode = true;
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_chapter, 2);
    key(&mut app, &ctx, egui::Key::ArrowLeft);
    assert_eq!(app.current_chapter, 1);
}
#[test]
fn text_edit_focus_popup_and_reader_overlays_do_not_turn_the_page() {
    let (_root, mut app) = app();
    let ctx = egui::Context::default();
    let editor = egui::Id::new("owned-shortcut-editor");
    let mut draft = "Note draft".to_owned();
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add(egui::TextEdit::singleline(&mut draft).id(editor))
                .request_focus();
        });
    });
    assert!(ctx.wants_keyboard_input());
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 1);
    ctx.memory_mut(|memory| memory.surrender_focus(editor));
    ctx.memory_mut(|memory| memory.open_popup(egui::Id::new("owned-shortcut-popup")));
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 1);
    ctx.memory_mut(|memory| memory.close_popup());
    app.show_sharing_panel = true;
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 1);
    app.show_sharing_panel = false;
    app.show_reader_introduction = true;
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 1);
    app.show_reader_introduction = false;
    app.view = AppView::Library;
    key(&mut app, &ctx, egui::Key::ArrowRight);
    assert_eq!(app.current_page, 1);
}

use egui::{Key, Modifiers, ViewportCommand};
use global_hotkey::hotkey::{Code, HotKey};

fn primary() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        }
    } else {
        Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        }
    }
}

fn press(
    app: &mut ReaderApp,
    ctx: &egui::Context,
    key: Key,
    modifiers: Modifiers,
    fullscreen: bool,
) -> Vec<ViewportCommand> {
    let mut input = egui::RawInput {
        modifiers,
        events: [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            })
            .collect(),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .fullscreen = Some(fullscreen);
    let result = ctx.run(input, |ctx| app.handle_reader_shortcuts(ctx));
    result.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .clone()
}

#[test]
fn fullscreen_uses_native_state_and_esc_respects_panels_and_popup() {
    let (_root, mut app) = app();
    let ctx = egui::Context::default();
    let (key, mods) = if cfg!(target_os = "macos") {
        (Key::F, primary() | Modifiers::CTRL)
    } else {
        (Key::F11, Modifiers::NONE)
    };
    app.view = AppView::Library;
    assert!(press(&mut app, &ctx, key, mods, false).contains(&ViewportCommand::Fullscreen(true)));
    app.view = AppView::Reader;
    app.reader_chrome.reveal(0.);
    app.current_block = 123;
    app.current_char_offset = 45;
    let before = app.reader_location();
    app.show_about = true;
    let esc = |app: &mut ReaderApp| {
        press(app, &ctx, Key::Escape, Modifiers::NONE, true)
            .contains(&ViewportCommand::Fullscreen(false))
    };
    assert!(!esc(&mut app));
    assert!(!app.show_about && !app.reader_chrome.visible);
    assert!(app.keyboard.fullscreen_seen && app.keyboard.hint_until > 0.);
    app.show_search = true;
    assert!(!esc(&mut app));
    assert!(!app.show_search);
    ctx.memory_mut(|m| m.open_popup(egui::Id::new("quick")));
    assert!(!esc(&mut app));
    ctx.memory_mut(|m| m.close_popup());
    assert!(esc(&mut app));
    assert!(press(&mut app, &ctx, key, mods, true).contains(&ViewportCommand::Fullscreen(false)));
    press(&mut app, &ctx, key, mods, false);
    press(&mut app, &ctx, key, mods, true);
    assert_eq!(app.keyboard.hint_until, 0.);
    assert_eq!(before, app.reader_location());
}

#[test]
fn disabled_and_reassigned_keys_persist_and_legacy_hide_is_independent() {
    let (dir, mut app) = app();
    let f11 = HotKey::new(None, Code::F11);
    let bindings = &mut app.keyboard.bindings;
    let hide = &mut app.floating_style.hide_key;
    bindings.set(Hide, Some(f11), hide).unwrap();
    bindings.set(Fullscreen, Some(f11), hide).unwrap();
    bindings.set(Next, None, hide).unwrap();
    bindings
        .set(Toolbar, Some(Next.default_key()), hide)
        .unwrap();
    assert_eq!(
        bindings.set(Next, Some(Next.default_key()), hide),
        Err(Some(Toolbar))
    );
    assert_eq!(bindings.set(GlobalNext, Some(f11), hide), Err(Some(Hide)));
    assert_eq!(bindings.set(Hide, None, hide), Err(None));
    drop(app);
    let mut restored = ReaderApp::from_data_dir(dir.path().to_string_lossy().into_owned());
    assert_eq!(restored.floating_style.hide_key, f11);
    restored.view = AppView::Reader;
    restored.reader_chrome.hide();
    let ctx = egui::Context::default();
    key(&mut restored, &ctx, Key::F6);
    assert!(!restored.reader_chrome.visible);
    key(&mut restored, &ctx, Key::ArrowRight);
    assert!(restored.reader_chrome.visible);
    assert!(press(&mut restored, &ctx, Key::F11, Modifiers::NONE, false)
        .contains(&ViewportCommand::Fullscreen(true)));
}

#[test]
fn exact_modifiers_reader_actions_and_focused_search() {
    let (_dir, mut app) = app();
    let ctx = egui::Context::default();
    press(&mut app, &ctx, Key::ArrowRight, Modifiers::SHIFT, false);
    assert_eq!(app.current_page, 1);
    app.show_toc = false;
    press(&mut app, &ctx, Key::T, primary(), false);
    assert!(app.show_toc);
    press(&mut app, &ctx, Key::B, primary() | Modifiers::SHIFT, false);
    assert!(app.show_annotations);
    press(&mut app, &ctx, Key::F, primary(), false);
    assert!(app.show_search && !app.show_annotations && app.keyboard.focus_search);
    let _ = ctx.run(Default::default(), |ctx| app.render_search_panel(ctx));
    assert!(ctx.wants_keyboard_input());
    assert!(!app.keyboard.focus_search);
}

#[test]
fn every_default_is_valid_and_unique_within_its_scope() {
    let bindings = Bindings::default();
    let hide = Hide.default_key();
    for &action in MAIN.iter().chain(READING).chain(FLOATING) {
        let key = action.default_key();
        assert!(action.accepts(key), "{action:?}");
        assert_eq!(bindings.conflict(action, key, hide), None, "{action:?}");
        assert_eq!(key.to_string().parse::<HotKey>().unwrap(), key);
    }
}

#[test]
fn focus_loss_and_holding_a_key_do_not_toggle_fullscreen() {
    let (_dir, mut app) = app();
    app.keyboard
        .bindings
        .set(
            Fullscreen,
            Some(HotKey::new(None, Code::F11)),
            &mut app.floating_style.hide_key,
        )
        .unwrap();
    let ctx = egui::Context::default();
    for (focused, expected) in [(true, true), (true, false), (false, false)] {
        let input = egui::RawInput {
            focused,
            events: vec![egui::Event::Key {
                key: if focused { Key::F11 } else { Key::ArrowRight },
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let result = ctx.run(input, |ctx| app.handle_reader_shortcuts(ctx));
        assert_eq!(
            result.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Fullscreen(true)),
            expected
        );
    }
    assert_eq!(app.current_page, 1);
}

#[test]
fn note_save_is_scoped_to_the_active_editor_and_preserves_plain_enter() {
    let (_dir, app) = app();
    let ctx = egui::Context::default();
    let id = egui::Id::new("editor_test");
    let mut draft = String::from("Draft");
    for modifiers in [Modifiers::NONE, Modifiers::CTRL] {
        let input = egui::RawInput {
            modifiers,
            events: [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .collect(),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            ctx.memory_mut(|m| m.request_focus(id));
            assert!(!app.note_save_pressed(ctx, id.with("other")));
            assert_eq!(app.note_save_pressed(ctx, id), modifiers.ctrl);
            assert_eq!(ctx.input(|i| i.key_pressed(Key::Enter)), !modifiers.ctrl);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add(egui::TextEdit::multiline(&mut draft).id(id));
            });
        });
    }
    assert_eq!(draft.matches('\n').count(), 1);
}

#[test]
fn floating_from_fullscreen_restores_windowed_placement_before_reentering() {
    let (_dir, mut app) = app();
    app.book = Some(
        reader_core::epub::EpubBook::open_lazy(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../core/tests/fixtures/native-reading-modes.epub"
        ))
        .unwrap(),
    );
    let ctx = egui::Context::default();
    let size = egui::vec2(850., 650.);
    let pos = egui::pos2(125., 85.);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.outer_rect = Some(egui::Rect::from_min_size(pos, size));
    viewport.maximized = Some(true);
    viewport.fullscreen = Some(false);
    let _ = ctx.run(input, |ctx| app.handle_reader_shortcuts(ctx));
    press(&mut app, &ctx, Key::P, primary() | Modifiers::SHIFT, true);
    assert!(app.floating.is_some());
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };
    let out = ctx.run(input, |ctx| app.render_floating(ctx));
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.ends_with(&[
        ViewportCommand::InnerSize(size),
        ViewportCommand::OuterPosition(pos),
        ViewportCommand::Maximized(true),
        ViewportCommand::Fullscreen(true),
    ]));
}
