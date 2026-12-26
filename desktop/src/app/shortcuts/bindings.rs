//! Local actions and floating-window global hotkeys share one conflict model.
use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Fullscreen,
    Configure,
    Open,
    Search,
    Stats,
    Previous,
    Next,
    PrevChapter,
    NextChapter,
    Toolbar,
    Contents,
    Bookmark,
    Notes,
    SaveNote,
    Appearance,
    Night,
    Speech,
    Float,
    Library,
    FloatPrevious,
    FloatNext,
    PageUp,
    PageDown,
    Auto,
    Preview,
    GlobalPrevious,
    GlobalNext,
    Hide,
}
use Action::*;

pub(crate) const MAIN: &[Action] = &[Fullscreen, Configure, Open, Search, Stats];
pub(crate) const READING: &[Action] = &[
    Previous,
    Next,
    PrevChapter,
    NextChapter,
    Toolbar,
    Contents,
    Bookmark,
    Notes,
    SaveNote,
    Appearance,
    Night,
    Speech,
    Float,
    Library,
];
pub(crate) const FLOATING: &[Action] = &[
    FloatPrevious,
    FloatNext,
    PageUp,
    PageDown,
    Auto,
    Preview,
    GlobalPrevious,
    GlobalNext,
    Hide,
];

pub(crate) fn ctrl_alt(code: Code) -> HotKey {
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), code)
}

impl Action {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Fullscreen => "keys.fullscreen",
            Configure => "keys.title",
            Open => "library.open_new",
            Search => "keys.search",
            Stats => "stats.title",
            Previous => "keys.previous",
            Next => "keys.next",
            PrevChapter => "keys.prev_chapter",
            NextChapter => "keys.next_chapter",
            Toolbar => "keys.toolbar",
            Contents => "nav.toc",
            Bookmark => "keys.bookmark",
            Notes => "reader.bookmarks_notes",
            SaveNote => "keys.save_note",
            Appearance => "settings.appearance_title",
            Night => "keys.night",
            Speech => "keys.speech",
            Float => "floating.title",
            Library => "nav.back_to_library",
            FloatPrevious => "reader.previous_page",
            FloatNext => "reader.next_page",
            PageUp => "keys.alt_previous",
            PageDown => "keys.alt_next",
            Auto => "floating.auto",
            Preview => "floating.preview",
            GlobalPrevious => "keys.global_previous",
            GlobalNext => "keys.global_next",
            Hide => "keys.hide",
        }
    }

    pub(crate) fn default_key(self) -> HotKey {
        let primary = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        let cmd = |code| HotKey::new(Some(primary), code);
        let shift = |code| HotKey::new(Some(primary | Modifiers::SHIFT), code);
        let plain = |code| HotKey::new(None, code);
        match self {
            Fullscreen if cfg!(target_os = "macos") => {
                HotKey::new(Some(Modifiers::META | Modifiers::CONTROL), Code::KeyF)
            }
            Fullscreen => plain(Code::F11),
            Configure => shift(Code::KeyK),
            Open => cmd(Code::KeyO),
            Search => cmd(Code::KeyF),
            Stats => shift(Code::KeyS),
            Previous | FloatPrevious => plain(Code::ArrowLeft),
            Next | FloatNext => plain(Code::ArrowRight),
            PrevChapter => cmd(Code::ArrowLeft),
            NextChapter => cmd(Code::ArrowRight),
            Toolbar => plain(Code::F6),
            Contents => cmd(Code::KeyT),
            Bookmark => cmd(Code::KeyD),
            Notes => shift(Code::KeyB),
            SaveNote => HotKey::new(Some(Modifiers::CONTROL), Code::Enter),
            Appearance => cmd(Code::Comma),
            Night => shift(Code::KeyL),
            Speech => shift(Code::KeyR),
            Float => shift(Code::KeyP),
            Library => cmd(Code::KeyL),
            PageUp => plain(Code::PageUp),
            PageDown => plain(Code::PageDown),
            Auto => plain(Code::Space),
            Preview => cmd(Code::KeyR),
            GlobalPrevious => ctrl_alt(Code::ArrowLeft),
            GlobalNext => ctrl_alt(Code::ArrowRight),
            Hide => ctrl_alt(Code::KeyH),
        }
    }

    pub(crate) fn accepts(self, hotkey: HotKey) -> bool {
        let name = hotkey.key.to_string();
        let function = name
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=12).contains(&n));
        let modified = hotkey
            .mods
            .intersects(Modifiers::ALT | Modifiers::CONTROL | Modifiers::META);
        let alphanumeric = name.starts_with("Key") || name.starts_with("Digit");
        let arrow = name.starts_with("Arrow");
        match self {
            SaveNote => {
                function
                    || (hotkey.mods.intersects(Modifiers::CONTROL | Modifiers::META)
                        && matches!(hotkey.key, Code::Enter | Code::KeyS))
            }
            Hide => function || (modified && alphanumeric),
            GlobalPrevious | GlobalNext => function || (modified && (alphanumeric || arrow)),
            _ => {
                function
                    || alphanumeric
                    || arrow
                    || matches!(
                        hotkey.key,
                        Code::PageUp
                            | Code::PageDown
                            | Code::Space
                            | Code::Home
                            | Code::End
                            | Code::Comma
                            | Code::Period
                            | Code::Slash
                            | Code::Minus
                            | Code::Equal
                    )
            }
        }
    }
}

pub(crate) fn hotkey(key: egui::Key, modifiers: egui::Modifiers) -> Option<HotKey> {
    let code = match key {
        egui::Key::Equals => Code::Equal,
        _ => key.name().parse::<HotKey>().ok()?.key,
    };
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, modifiers.ctrl);
    mods.set(Modifiers::ALT, modifiers.alt);
    mods.set(Modifiers::SHIFT, modifiers.shift);
    mods.set(Modifiers::META, modifiers.mac_cmd);
    Some(HotKey::new(Some(mods), code))
}

pub(crate) fn shortcut_label(key: HotKey) -> String {
    let mut parts = Vec::new();
    for (modifier, name) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::META, "Cmd"),
    ] {
        if key.mods.contains(modifier) {
            parts.push(name);
        }
    }
    let code = key.key.to_string();
    parts.push(match key.key {
        Code::ArrowLeft => "←",
        Code::ArrowRight => "→",
        Code::ArrowUp => "↑",
        Code::ArrowDown => "↓",
        Code::Comma => ",",
        Code::Period => ".",
        Code::Slash => "/",
        Code::Minus => "-",
        Code::Equal => "=",
        _ => code.trim_start_matches("Key").trim_start_matches("Digit"),
    });
    parts.join(" + ")
}

// Only persist overrides. A missing entry tracks the platform default, null disables it.
// Hide stays in FloatingStyle for backwards compatibility and the in-window recorder.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Bindings(BTreeMap<Action, Option<HotKey>>);

impl Bindings {
    pub(crate) fn get(&self, action: Action, hide: HotKey) -> Option<HotKey> {
        if action == Hide {
            return Some(hide);
        }
        self.0
            .get(&action)
            .copied()
            .unwrap_or_else(|| Some(action.default_key()))
    }

    pub(crate) fn conflict(&self, action: Action, key: HotKey, hide: HotKey) -> Option<Action> {
        let conflicts = |&other: &Action| other != action && self.get(other, hide) == Some(key);
        if FLOATING.contains(&action) {
            FLOATING.iter().copied().find(conflicts)
        } else {
            MAIN.iter().chain(READING).copied().find(conflicts)
        }
    }

    pub(crate) fn set(
        &mut self,
        action: Action,
        value: Option<HotKey>,
        hide: &mut HotKey,
    ) -> Result<(), Option<Action>> {
        if let Some(key) = value {
            if !action.accepts(key) {
                return Err(None);
            }
            if let Some(other) = self.conflict(action, key, *hide) {
                return Err(Some(other));
            }
        }
        if action == Hide {
            *hide = value.ok_or(None)?;
        } else if value == Some(action.default_key()) {
            self.0.remove(&action);
        } else {
            self.0.insert(action, value);
        }
        Ok(())
    }

    pub(crate) fn validate(&mut self, hide: HotKey) {
        self.0.remove(&Hide);
        // A previous version allowed Cmd/Ctrl+R for hide. Keep that choice usable.
        if self
            .0
            .iter()
            .any(|(&a, v)| v.is_some_and(|k| !a.accepts(k) || self.conflict(a, k, hide).is_some()))
        {
            self.0.clear();
        }
        if self.get(Preview, hide) == Some(hide) {
            self.0.insert(Preview, None);
        }
    }

    pub(crate) fn matching(
        &self,
        ctx: &egui::Context,
        hide: HotKey,
        actions: &[Action],
    ) -> Option<Action> {
        ctx.input(|input| {
            if !input.focused {
                return None;
            }
            input.events.iter().find_map(|event| {
                let egui::Event::Key {
                    key,
                    physical_key,
                    modifiers,
                    pressed: true,
                    repeat,
                    ..
                } = event
                else {
                    return None;
                };
                let key = hotkey(physical_key.unwrap_or(*key), *modifiers)?;
                actions.iter().copied().find(|&a| {
                    self.get(a, hide) == Some(key)
                        && (!repeat
                            || matches!(
                                a,
                                Previous | Next | FloatPrevious | FloatNext | PageUp | PageDown
                            ))
                })
            })
        })
    }
}
