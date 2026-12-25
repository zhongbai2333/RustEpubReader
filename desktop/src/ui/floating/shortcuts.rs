use super::FloatingReader;
use eframe::egui::{self, Key};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager,
};
use std::time::{Duration, Instant};

pub(super) fn ctrl_alt(code: Code) -> HotKey {
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), code)
}

pub(super) fn default_hide_key() -> HotKey {
    ctrl_alt(Code::KeyH)
}

pub(super) fn shortcut_label(key: HotKey) -> String {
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
    parts.push(code.trim_start_matches("Key").trim_start_matches("Digit"));
    parts.join(" + ")
}

pub(super) fn recorded_shortcut(key: Key, modifiers: egui::Modifiers) -> Option<HotKey> {
    let name = key.name();
    let function = name
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    if !function
        && !(name.len() == 1
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && (modifiers.ctrl || modifiers.alt || modifiers.mac_cmd))
    {
        return None;
    }
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, modifiers.ctrl);
    mods.set(Modifiers::ALT, modifiers.alt);
    mods.set(Modifiers::SHIFT, modifiers.shift);
    mods.set(Modifiers::META, modifiers.mac_cmd);
    Some(HotKey::new(Some(mods), name.parse::<HotKey>().ok()?.key))
}

// The window and the system can both report the same keystroke. Pair only
// opposite sources so two deliberate presses on either path remain distinct.
#[derive(Default)]
pub(super) struct HidePress {
    last: Option<(Instant, bool)>,
}

impl HidePress {
    pub(super) fn accept(&mut self, now: Instant, global: bool) -> bool {
        if self.last.is_some_and(|(then, source)| {
            source != global && now.duration_since(then) < Duration::from_millis(125)
        }) {
            self.last = None;
            return false;
        }
        self.last = Some((now, global));
        true
    }
}

pub(super) fn pressed_key(ctx: &egui::Context) -> Option<(Key, egui::Modifiers)> {
    ctx.input(|i| {
        i.events.iter().find_map(|event| match event {
            egui::Event::Key {
                key,
                physical_key,
                modifiers,
                pressed: true,
                repeat: false,
            } => Some((physical_key.unwrap_or(*key), *modifiers)),
            _ => None,
        })
    })
}

pub(super) struct Shortcuts {
    manager: GlobalHotKeyManager,
    keys: Vec<HotKey>,
}

impl Shortcuts {
    pub(super) fn new(hide: HotKey) -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        // XWayland cannot guarantee that the unlock shortcut reaches us.
        if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return None;
        }
        let manager = GlobalHotKeyManager::new().ok()?;
        let keys = [ctrl_alt(Code::ArrowLeft), ctrl_alt(Code::ArrowRight), hide]
            .into_iter()
            .filter(|&key| manager.register(key).is_ok())
            .collect();
        while GlobalHotKeyEvent::receiver().try_recv().is_ok() {}
        Some(Self { manager, keys })
    }

    fn replace_hide(&mut self, old: HotKey, new: HotKey) -> bool {
        if new == old && self.keys.contains(&old) {
            return true;
        }
        // Reserve the replacement first, so a conflict cannot strand a hidden reader.
        if self.keys.contains(&new) || self.manager.register(new).is_err() {
            return false;
        }
        if self.keys.contains(&old) && self.manager.unregister(old).is_err() {
            let _ = self.manager.unregister(new);
            return false;
        }
        self.keys.retain(|&key| key != old);
        self.keys.push(new);
        true
    }
}
impl Drop for Shortcuts {
    fn drop(&mut self) {
        let _ = self.manager.unregister_all(&self.keys);
    }
}

impl FloatingReader {
    pub(super) fn available(&self, key: HotKey) -> bool {
        self.shortcuts
            .as_ref()
            .is_some_and(|s| s.keys.contains(&key))
    }

    pub(super) fn change_shortcut(&mut self, key: HotKey) {
        self.recording = false;
        if self
            .shortcuts
            .as_mut()
            .is_some_and(|s| s.replace_hide(self.style.hide_key, key))
        {
            self.style.hide_key = key;
            self.shortcut_error = None;
        } else {
            self.shortcut_error = Some("floating.shortcut_busy");
        }
    }

    pub(super) fn capture_shortcut(&mut self, ctx: &egui::Context) {
        // A floating window can receive a click before the platform grants focus.
        // Cancel only on an actual focus loss, not while waiting for activation.
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(false))) {
            self.recording = false;
            return;
        }
        if let Some((key, modifiers)) = pressed_key(ctx) {
            self.recording = false;
            if key == Key::Escape {
                self.shortcut_error = None;
            } else if let Some(candidate) = recorded_shortcut(key, modifiers) {
                self.change_shortcut(candidate);
            } else {
                self.shortcut_error = Some("floating.shortcut_invalid");
            }
            ctx.request_repaint();
        }
    }
}
