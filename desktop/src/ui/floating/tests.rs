use super::*;
fn frame(ctx: &egui::Context, app: &mut ReaderApp, width: f32, key: Option<Key>) {
    let events = key
        .into_iter()
        .map(|key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        })
        .collect();
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(width, 130.),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.render_floating(ctx),
    );
}

fn floating_fixture(path: &str) -> (tempfile::TempDir, ReaderApp, egui::Context) {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let dir = tempfile::tempdir().unwrap();
    let mut app = ReaderApp::from_data_dir(dir.path().to_string_lossy().into_owned());
    app.view = AppView::Reader;
    app.book = Some(
        reader_core::epub::EpubBook::open(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path),
        )
        .unwrap(),
    );
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name("ReaderFont".into()),
        fonts.families[&egui::FontFamily::Proportional].clone(),
    );
    ctx.set_fonts(fonts);
    let opened = ctx.run(Default::default(), |ctx| app.open_floating(ctx));
    assert!(opened.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .contains(&Cmd::InnerSize(vec2(400., 450.))));
    (dir, app, ctx)
}

#[test]
fn consecutive_illustrations_share_a_book_anchor_but_turn_independently() {
    use reader_core::epub::{parser::SupplementalImage, InlineStyle, TextSpan};
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/illustrations.epub");
    let book = app.book.as_mut().unwrap();
    let make_picture = |height, name: &str, after| {
        let mut bytes = Vec::new();
        image::DynamicImage::new_rgba8(90, height)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        SupplementalImage {
            block: 0,
            after,
            alt: Some(name.into()),
            data: Arc::new(bytes),
        }
    };
    book.chapters[0].native_document = Default::default();
    book.chapters[0].blocks = vec![ContentBlock::Paragraph {
        native_style: Default::default(),
        spans: vec![TextSpan {
            text: "Hello".into(),
            style: InlineStyle::Normal,
            link_url: None,
            correction: None,
        }],
        anchor_id: None,
    }];
    book.supplemental_images.insert(
        0,
        vec![
            make_picture(180, "first", false),
            make_picture(180, "second", false),
            make_picture(18, "small", true),
        ],
    );
    frame(&ctx, &mut app, 320., None);
    let layout = app.floating.as_ref().unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.pages.len(), 3);
    for (n, name) in ["first", "second", "small"].iter().enumerate() {
        let page = &layout.pages[n];
        assert_eq!(page.pictures[0].alt.as_deref(), Some(*name));
        assert_eq!(page.slices.is_empty(), n < 2);
        assert_eq!(layout.stop(n), (Point::default(), n));
        assert_eq!(layout.locate(Point::default(), n), n);
    }
    let rect = layout.pages[0].pictures[0].rect;
    assert!((rect.width() / rect.height() - 0.5).abs() < 0.001);
    for (key, n) in [
        (Key::ArrowRight, 1),
        (Key::ArrowRight, 2),
        (Key::ArrowLeft, 1),
    ] {
        frame(&ctx, &mut app, 320., Some(key));
        assert_eq!(app.floating.as_ref().unwrap().occurrence, n);
        assert_eq!(app.reader_location(), Point::default());
    }
    let _ = ctx.run(Default::default(), |ctx| {
        app.floating.as_mut().unwrap().preview(ctx)
    });
    frame(&ctx, &mut app, 720., Some(Key::Escape));
    let f = app.floating.as_mut().unwrap();
    assert!(f.preview.is_none());
    assert_eq!(f.occurrence, 1);
    f.style.images = false;
    app.floating_style = f.style;
    frame(&ctx, &mut app, 320., None);
    let f = app.floating.as_ref().unwrap();
    assert_eq!(f.occurrence, 0);
    assert!(f.history.is_empty());
    let pages = &f.layout.as_ref().unwrap().pages;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].timing.delay_ms(120, 0, false), 2500);
    assert!(pages[0].pictures.is_empty());
}

#[test]
fn paragraph_indent_uses_book_style_and_does_not_shift_offsets() {
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-typography.epub");
    app.text_indent = 2;
    let _ = ctx.run(Default::default(), |ctx| {
        let layout = ChapterLayout::measure(
            &mut app,
            &ctx.debug_painter(),
            0,
            vec2(160., 32.),
            20.,
            false,
        )
        .unwrap();
        let first_row = |block| {
            layout
                .pages
                .iter()
                .flat_map(|page| &page.slices)
                .find(|slice| slice.block == block)
                .unwrap()
                .galley
                .clone()
        };
        assert_eq!(first_row(0).rows[0].rect.left(), 0.); // Heading
        let paragraph = first_row(1);
        assert_eq!(paragraph.rows[0].rect.left(), 30.); // #inline has text-indent: 1.5em
        assert_eq!(paragraph.rows[1].rect.left(), 0.);
        assert_eq!(first_row(2).rows[0].rect.left(), 40.); // User setting
        assert_eq!(first_row(3).rows[0].rect.left(), 0.); // Block quote
        let continuation = layout
            .pages
            .iter()
            .find(|p| p.start.block == 1 && p.start.char_offset > 0)
            .unwrap();
        assert_eq!(
            continuation.start.char_offset,
            paragraph.rows[0].char_count_including_newline()
        );
        let source = app.book.as_ref().unwrap().chapters[0].blocks[1].source_text();
        assert_eq!(paragraph.text(), source);
    });
}

#[test]
fn narrow_header_buttons_toggle_independently_without_turning_the_page() {
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-reading-modes.epub");
    let start = app.reader_location();
    let run = |app: &mut ReaderApp, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(320., 450.),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.render_floating(ctx),
        )
    };
    run(&mut app, vec![]);
    let click = |app: &mut ReaderApp, x| {
        let pos = egui::pos2(x, 23.);
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(app, vec![egui::Event::PointerMoved(pos), pointer(true)]);
        run(app, vec![pointer(false)])
    };
    for level in [egui::WindowLevel::Normal, egui::WindowLevel::AlwaysOnTop] {
        let out = click(&mut app, 259.);
        assert!(out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&Cmd::WindowLevel(level)));
        assert!(!app.floating.as_ref().unwrap().stealth);
    }
    for state in [true, false] {
        click(&mut app, 225.);
        let f = app.floating.as_ref().unwrap();
        assert_eq!(f.stealth, state);
        assert!(f.pinned && f.drawer.is_none());
        assert_eq!(app.reader_location(), start);
    }
    click(&mut app, 293.);
    assert!(app.floating.is_none());
}

#[test]
fn stealth_keeps_the_window_and_only_draws_inside() {
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-reading-modes.epub");
    let start = app.reader_location();
    app.floating.as_mut().unwrap().stealth = true;
    let inside = egui::Event::PointerMoved(egui::pos2(130., 80.));
    for (event, painted) in [
        (inside.clone(), true),
        (egui::Event::PointerGone, false),
        (inside, true),
    ] {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(480., 242.),
                )),
                events: vec![event],
                ..Default::default()
            },
            |ctx| app.render_floating(ctx),
        );
        assert_eq!(!output.shapes.is_empty(), painted);
        let f = app.floating.as_ref().unwrap();
        assert!(f.stealth && !f.hidden);
        assert!(!output.viewport_output.values().any(|viewport| viewport
            .commands
            .iter()
            .any(|cmd| matches!(cmd, Cmd::MousePassthrough(true)))));
        assert_eq!(start, app.reader_location());
    }
    // Explicit hide/unhide must restore input without disabling stealth.
    for hidden in [true, false] {
        let out = ctx.run(Default::default(), |ctx| {
            app.floating.as_mut().unwrap().set_hidden(ctx, hidden);
        });
        assert!(out.viewport_output.values().any(|viewport| viewport
            .commands
            .iter()
            .any(|cmd| matches!(cmd, Cmd::MousePassthrough(enabled) if *enabled == hidden))));
        assert!(app.floating.as_ref().unwrap().stealth);
    }
    frame(&ctx, &mut app, 480., Some(Key::Escape));
    assert!(!app.floating.as_ref().unwrap().stealth);
    let _ = ctx.run(Default::default(), |ctx| {
        let f = app.floating.as_mut().unwrap();
        f.toggle_drawer(ctx, Drawer::Speech);
        assert!(f.drawer == Some(Drawer::Speech));
        f.toggle_drawer(ctx, Drawer::Settings);
        assert!(f.drawer == Some(Drawer::Settings));
        f.toggle_drawer(ctx, Drawer::Settings);
        assert!(f.drawer.is_none());
    });
    assert!(!app.tts_playing);
}

#[test]
fn manual_turn_wins_at_deadline_and_defers_only_one_auto_turn() {
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-reading-modes.epub");
    app.current_chapter = 19;
    let start = app.reader_location();
    frame(&ctx, &mut app, 320., Some(Key::Space));
    let expire = |app: &mut ReaderApp| {
        let floating = app.floating.as_mut().unwrap();
        floating.auto_turn.as_mut().unwrap().started -= Duration::from_secs(300);
    };
    expire(&mut app);
    frame(&ctx, &mut app, 320., None);
    let next = app.reader_location();
    assert_ne!(next, start);
    expire(&mut app);
    frame(&ctx, &mut app, 320., Some(Key::ArrowLeft));
    assert_eq!(app.reader_location(), start);
    let turn = app.floating.as_ref().unwrap().auto_turn.as_ref().unwrap();
    assert!(turn.after_manual_turn);
    expire(&mut app);
    frame(&ctx, &mut app, 320., None);
    assert_eq!(app.reader_location(), next);
    let turn = app.floating.as_ref().unwrap().auto_turn.as_ref().unwrap();
    assert!(!turn.after_manual_turn);
}

#[test]
fn reflow_turn_back_and_exit_preserve_location() {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let dir = tempfile::tempdir().unwrap();
    let mut app = ReaderApp::from_data_dir(dir.path().to_string_lossy().into_owned());
    app.view = AppView::Reader;
    app.book = Some(
        reader_core::epub::EpubBook::open(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/fixtures/native-reading-modes.epub"),
        )
        .unwrap(),
    );
    app.current_chapter = 19;
    app.current_block = 3;
    app.current_char_offset = 7;
    let start = app.reader_location();
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name("ReaderFont".into()),
        fonts.families[&egui::FontFamily::Proportional].clone(),
    );
    ctx.set_fonts(fonts);
    let _ = ctx.run(Default::default(), |ctx| app.open_floating(ctx));
    frame(&ctx, &mut app, 420., None);
    frame(&ctx, &mut app, 320., None);
    assert_eq!(app.reader_location(), start);
    let layout = app.floating.as_ref().unwrap().layout.as_ref().unwrap();
    let index = layout.index(start);
    let next = layout.pages[index + 1].start;
    let total = layout.pages.len();
    assert!(layout.pages.windows(2).all(|p| p[0].start < p[1].start));
    for (i, page) in layout.pages.iter().enumerate() {
        assert_eq!(layout.index(page.start), i);
        assert!(page
            .slices
            .iter()
            .all(|s| s.top + s.height <= layout.key.1.y + 0.1));
    }
    frame(&ctx, &mut app, 320., Some(Key::ArrowRight));
    assert_eq!(app.reader_location(), next);
    let layout = app.floating.as_ref().unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.index(next), index + 1);
    assert_eq!(layout.pages.len(), total);
    frame(&ctx, &mut app, 360., Some(Key::ArrowLeft));
    assert_eq!(app.reader_location(), start);
    frame(&ctx, &mut app, 360., Some(Key::Escape));
    assert!(app.floating.is_none());
    assert_eq!(app.reader_navigation.restored_locator, Some(start));
}

#[test]
fn drawer_animates_inside_one_resize_and_preserves_body_height() {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let dir = tempfile::tempdir().unwrap();
    let mut app = ReaderApp::from_data_dir(dir.path().to_string_lossy().into_owned());
    app.book = Some(
        reader_core::epub::EpubBook::open(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/fixtures/native-reading-modes.epub"),
        )
        .unwrap(),
    );
    let ctx = egui::Context::default();
    let opened = ctx.run(Default::default(), |ctx| app.open_floating(ctx));
    let commands = &opened.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.contains(&Cmd::Decorations(false)));
    #[cfg(target_os = "macos")]
    assert!(commands.contains(&Cmd::Transparent(true)));

    let base = 242.;
    let extra = Drawer::Settings.height();
    let expanded = base + extra;
    for (time, native, toggle, visible, resize) in [
        (1., base, true, 0., Some(expanded)),
        (1.125, expanded, false, extra / 2., None),
        (1.25, expanded, false, extra, None),
        (2., expanded, true, extra, None),
        (2.125, expanded, false, extra / 2., None),
        (2.25, expanded, false, 0., Some(base)),
        (2.26, expanded, false, 0., None),
        (2.3, base, false, 0., None),
    ] {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(480., native),
                )),
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                let f = app.floating.as_mut().unwrap();
                if toggle {
                    f.toggle_drawer(ctx, Drawer::Settings);
                }
                let g = f.drawer_geometry(ctx);
                assert_eq!(g.extra, visible);
                assert_eq!(g.rect.height() - g.extra, base);
            },
        );
        let sizes: Vec<_> = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                Cmd::InnerSize(size) => Some(size.y),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, resize.into_iter().collect::<Vec<_>>());
    }
    let f = app.floating.take().unwrap();
    assert!(f.transition.is_none());
    let mut closing = Some(f);
    let closed = ctx.run(Default::default(), |ctx| {
        app.restore_window(ctx, closing.take().unwrap())
    });
    let commands = &closed.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.contains(&Cmd::Decorations(true)));
    #[cfg(target_os = "macos")]
    assert!(commands.contains(&Cmd::Transparent(false)));
}

#[test]
fn drawer_motion_reverses_without_jumping() {
    let mut motion = DrawerTransition {
        start: 1.,
        base: 242.,
        from: 0.,
        outgoing: None,
        shrink_sent: false,
    };
    let target = Drawer::Settings.height();
    let halfway = motion.height(1.125, target);
    assert!((halfway - target / 2.).abs() < 0.01);
    assert_eq!(motion.height(1.25, target), target);
    motion.from = halfway;
    motion.start = 1.125;
    assert_eq!(motion.height(1.125, 0.), halfway);
    assert_eq!(motion.height(1.375, 0.), 0.);
}

#[test]
fn hide_press_pairs_duplicate_reports_in_either_order() {
    let now = Instant::now();
    for first in [true, false] {
        let mut press = HidePress::default();
        assert!(press.accept(now, first));
        assert!(!press.accept(now + Duration::from_millis(20), !first));
        assert!(press.accept(now + Duration::from_millis(40), first));
        assert!(press.accept(now + Duration::from_millis(80), first));
        assert!(press.accept(now + Duration::from_millis(300), !first));
    }
}

#[test]
fn shortcut_capture_keeps_navigation_and_legacy_settings_safe() {
    let mut legacy = serde_json::to_value(FloatingStyle::default()).unwrap();
    legacy.as_object_mut().unwrap().remove("hide_key");
    legacy.as_object_mut().unwrap().remove("speed");
    let style: FloatingStyle = serde_json::from_value(legacy).unwrap();
    assert_eq!(style.hide_key, ctrl_alt(Code::KeyH));
    assert_eq!(style.speed, 300);
    assert_eq!(shortcut_label(style.hide_key), "Ctrl + Alt + H");
    assert!(recorded_shortcut(Key::H, egui::Modifiers::NONE).is_none());
    assert!(recorded_shortcut(Key::Space, egui::Modifiers::CTRL).is_none());
    assert!(
        recorded_shortcut(Key::ArrowLeft, egui::Modifiers::CTRL | egui::Modifiers::ALT).is_none()
    );
    assert_eq!(
        recorded_shortcut(Key::F8, egui::Modifiers::NONE),
        Some(HotKey::new(None, Code::F8))
    );
    assert_eq!(
        shortcut_label(recorded_shortcut(Key::Num1, egui::Modifiers::ALT).unwrap()),
        "Alt + 1"
    );
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-reading-modes.epub");
    let at = app.reader_location();
    let f = app.floating.as_mut().unwrap();
    f.recording = true;
    let _ = ctx.run(
        egui::RawInput {
            focused: false,
            ..Default::default()
        },
        |ctx| f.capture_shortcut(ctx),
    );
    assert!(f.recording);
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        },
        |ctx| f.capture_shortcut(ctx),
    );
    assert!(!f.recording);
    for key in [Key::Escape, Key::ArrowRight, Key::Space, Key::F9] {
        app.floating.as_mut().unwrap().recording = true;
        frame(&ctx, &mut app, 400., Some(key));
        let f = app.floating.as_ref().unwrap();
        assert!(!f.recording && !f.hidden && f.auto_turn.is_none());
        assert_eq!(f.style.hide_key, default_hide_key());
        assert_eq!(app.reader_location(), at);
    }
}

#[test]
fn floating_palette_round_trips_independently_of_reader_colors() {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut app = ReaderApp::from_data_dir(path.clone());
    let main_color = app.reader_bg_color;
    app.floating_style.themes[0] = Palette {
        background: Some([240, 236, 230]),
        ink: Some([34, 64, 88]),
        transparency: 45,
    };
    app.floating_style.opacity = 150;
    app.floating_style.speed = 480;
    app.floating_style.hide_key =
        recorded_shortcut(Key::J, egui::Modifiers::CTRL | egui::Modifiers::SHIFT).unwrap();
    let expected = app.floating_style;
    assert!(expected.light());
    drop(app);
    let restored = ReaderApp::from_data_dir(path);
    assert!(restored.floating_style == expected);
    assert_eq!(restored.reader_bg_color, main_color);
}

#[test]
fn a_newline_after_an_emoji_starts_the_next_page_at_the_next_source_scalar() {
    let (_dir, mut app, ctx) = floating_fixture("../core/tests/fixtures/native-typography.epub");
    let chapter = &mut app.book.as_mut().unwrap().chapters[0];
    chapter.blocks = vec![ContentBlock::Paragraph {
        native_style: Default::default(),
        anchor_id: None,
        spans: ["a😀", "b\ncdef"]
            .map(|text| reader_core::epub::TextSpan {
                text: text.into(),
                style: reader_core::epub::InlineStyle::Normal,
                link_url: None,
                correction: None,
            })
            .to_vec(),
    }];
    let _ = ctx.run(Default::default(), |ctx| {
        let layout = ChapterLayout::measure(
            &mut app,
            &ctx.debug_painter(),
            0,
            vec2(300., 32.),
            20.,
            false,
        )
        .unwrap();
        assert_eq!(layout.pages.len(), 2);
        assert_eq!(layout.pages[1].start.char_offset, 4);
        assert_eq!(layout.pages[0].timing.delay_ms(120, 0, false), 1500);
        assert_eq!(layout.pages[1].timing.delay_ms(120, 0, false), 2000);
    });
}
