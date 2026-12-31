// "And the key of the house of David will I lay upon his shoulder; so he shall open, and none shall shut; and he shall shut, and none shall open." Isaiah 22:22 (KJV)
//! Keyboard shortcuts: every command that has (or could have) a key, and the
//! person's own keys from Settings › Keyboard shortcuts.
//!
//! A key is written "Ctrl+Alt+Shift+K", where Ctrl is ⌘ on a Mac. Only keys
//! that differ from the default are saved, by command id ("" = no key).

use std::collections::BTreeMap;

use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Command id (the menu's action id where there is one), label, group, default key.
pub const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("play:prev", "Previous", "Playback", "Z"),
    ("play:play", "Play", "Playback", "X"),
    ("play:pause", "Pause", "Playback", "C"),
    ("play:toggle", "Play / Pause", "Playback", "Space"),
    ("play:stop", "Stop", "Playback", "V"),
    ("play:fadestop", "Fade out and stop", "Playback", "Shift+V"),
    ("play:next", "Next", "Playback", "B"),
    ("play:back", "Back 5 seconds", "Playback", "Left"),
    ("play:fwd", "Forward 5 seconds", "Playback", "Right"),
    ("play:back30", "Back 30 seconds", "Playback", "Shift+Left"),
    ("play:fwd30", "Forward 30 seconds", "Playback", "Shift+Right"),
    ("play:repeat", "Repeat", "Playback", "R"),
    ("play:shuffle", "Shuffle", "Playback", "S"),
    ("vol:up", "Volume up", "Playback", "Up"),
    ("vol:down", "Volume down", "Playback", "Down"),
    ("open:file", "Play file…", "Files", "L"),
    ("open:folder", "Play folder…", "Files", "Shift+L"),
    ("jump", "Jump to file…", "Files", "J"),
    ("info", "File info…", "Files", "Alt+3"),
    ("fav:playing", "Add what's playing to Favorites", "Files", "F"),
    ("help", "Help…", "Files", ""),
    ("update:check", "Check for updates…", "Files", ""),
    ("win:playlist", "Playlist editor", "Windows", "Alt+E"),
    ("win:eq", "Equalizer", "Windows", "Alt+G"),
    ("win:vis", "G-Drop visualizer", "Windows", "Alt+K"),
    ("win:library", "Media Library", "Windows", "Alt+L"),
    ("win:gather", "Gather windows", "Windows", "Alt+W"),
    ("menu", "Main menu", "Windows", "Alt+F"),
    ("skin:load", "Load skin…", "Skins", ""),
    ("skin:museum", "Skin Museum…", "Skins", "Alt+S"),
    ("skin:surprise", "Surprise me", "Skins", ""),
    ("opt:top", "Always on top", "Options", "Ctrl+A"),
    ("opt:double", "Double size", "Options", "Ctrl+D"),
    ("zoom:in", "Bigger", "Options", "Ctrl+="),
    ("zoom:out", "Smaller", "Options", "Ctrl+-"),
    ("zoom:reset", "Normal size", "Options", "Ctrl+0"),
    ("opt:stopafter", "Stop after current track", "Options", "Ctrl+V"),
    ("opt:time", "Time elapsed / remaining", "Options", "Ctrl+T"),
];

/// Keys the system keeps for itself.
const RESERVED: &[&str] = &["Ctrl+Q", "Ctrl+H", "Ctrl+M", "Ctrl+Tab", "Alt+F4", "Alt+Tab"];

/// The key pressed, written the saved way; None for a modifier alone (and Escape).
pub fn combo(m: ModifiersState, key: &Key) -> Option<String> {
    let name = match key {
        Key::Character(c) => match c.as_str() {
            "+" => "=".to_owned(),
            " " => "Space".to_owned(),
            c => c.to_uppercase(),
        },
        Key::Named(n) => match n {
            NamedKey::Escape | NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super | NamedKey::Meta | NamedKey::AltGraph | NamedKey::CapsLock | NamedKey::Fn => return None,
            n => format!("{n:?}").trim_start_matches("Arrow").to_owned(),
        },
        _ => return None,
    };
    let mut s = String::new();
    if m.control_key() || m.super_key() {
        s += "Ctrl+";
    }
    if m.alt_key() {
        s += "Alt+";
    }
    if m.shift_key() {
        s += "Shift+";
    }
    Some(s + &name)
}

/// A key as the platform writes it: ⌥⇧⌘K on a Mac, Ctrl+Shift+K elsewhere.
pub fn show(k: &str) -> String {
    if !cfg!(target_os = "macos") {
        return k.to_owned();
    }
    let (mut ctrl, mut alt, mut shift, mut rest) = (false, false, false, k);
    loop {
        if let Some(r) = rest.strip_prefix("Ctrl+") {
            (ctrl, rest) = (true, r);
        } else if let Some(r) = rest.strip_prefix("Alt+") {
            (alt, rest) = (true, r);
        } else if let Some(r) = rest.strip_prefix("Shift+") {
            (shift, rest) = (true, r);
        } else {
            break;
        }
    }
    let key = match rest {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        r => r,
    };
    format!("{}{}{}{key}", if alt { "⌥" } else { "" }, if shift { "⇧" } else { "" }, if ctrl { "⌘" } else { "" })
}

pub fn label(id: &str) -> &'static str {
    COMMANDS.iter().find(|c| c.0 == id).map_or("", |c| c.1)
}

/// What can happen when a key is chosen.
#[derive(Debug, PartialEq)]
pub enum Pick {
    Done,
    /// The system keeps it.
    Reserved,
    /// Another command has it (its id).
    Taken(&'static str),
}

#[derive(Default, Clone)]
pub struct Keys {
    /// Command id → key, only where it differs from the default ("" = none).
    pub custom: BTreeMap<String, String>,
}

impl Keys {
    /// Saved keys, minus unknown commands and keys that can't be.
    pub fn load(saved: BTreeMap<String, String>) -> Keys {
        let custom = saved.into_iter().filter(|(id, k)| COMMANDS.iter().any(|c| c.0 == id) && (k.is_empty() || valid(k))).collect();
        Keys { custom }
    }

    pub fn key(&self, id: &str) -> String {
        match self.custom.get(id) {
            Some(k) => k.clone(),
            None => COMMANDS.iter().find(|c| c.0 == id).map_or("", |c| c.3).to_owned(),
        }
    }

    pub fn command(&self, combo: &str) -> Option<&'static str> {
        // (The person's own first: a key they chose may be a newer version's default.)
        let ids = || COMMANDS.iter().map(|c| c.0);
        let own = |id: &&str| self.custom.contains_key(*id);
        let find = |combo: &str| (!combo.is_empty()).then(|| ids().filter(own).chain(ids().filter(|id| !own(id))).find(|id| self.key(id) == combo)).flatten();
        // (+ is Shift and = on many keyboards: without a command of its own, it's the = key's.)
        find(combo).or_else(|| find(&format!("{}=", combo.strip_suffix("Shift+=")?)))
    }

    /// Gives `id` the key `k`; `steal` takes it from the command that has it.
    pub fn set(&mut self, id: &str, k: &str, steal: bool) -> Pick {
        if RESERVED.contains(&k) {
            return Pick::Reserved;
        }
        if let Some(other) = self.command(k).filter(|o| *o != id) {
            if !steal {
                return Pick::Taken(other);
            }
            self.put(other, "");
        }
        self.put(id, k);
        Pick::Done
    }

    pub fn reset(&mut self, id: &str) {
        self.custom.remove(id);
        // The default may be another command's key now: that one gives it up.
        let k = self.key(id);
        if let Some(other) = COMMANDS.iter().map(|c| c.0).find(|o| *o != id && !k.is_empty() && self.key(o) == k) {
            self.put(other, "");
        }
    }

    fn put(&mut self, id: &str, k: &str) {
        let default = COMMANDS.iter().find(|c| c.0 == id).map_or("", |c| c.3);
        if k == default {
            self.custom.remove(id);
        } else {
            self.custom.insert(id.to_owned(), k.to_owned());
        }
    }
}

fn valid(k: &str) -> bool {
    let last = k.rsplit('+').next().unwrap_or("");
    !last.is_empty() && !RESERVED.contains(&k) && k.split('+').rev().skip(1).all(|m| ["Ctrl", "Alt", "Shift"].contains(&m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_valid() {
        for (i, c) in COMMANDS.iter().enumerate() {
            assert!(c.3.is_empty() || valid(c.3), "{}", c.0);
            assert!(!COMMANDS[i + 1..].iter().any(|d| d.0 == c.0 || (!c.3.is_empty() && d.3 == c.3)), "{}", c.0);
        }
    }

    #[test]
    fn keys_change_clash_and_reset() {
        let mut k = Keys::default();
        assert_eq!(k.command("X"), Some("play:play"));
        assert_eq!(k.set("play:stop", "X", false), Pick::Taken("play:play"));
        assert_eq!(k.set("play:stop", "Ctrl+Q", false), Pick::Reserved);
        assert_eq!(k.set("play:stop", "X", true), Pick::Done);
        assert_eq!((k.command("X"), k.key("play:play")), (Some("play:stop"), String::new()));
        k.reset("play:play");
        assert_eq!((k.key("play:play"), k.key("play:stop")), ("X".to_owned(), String::new()));
        k.reset("play:stop");
        assert!(k.custom.is_empty());
        // Clear: no key, whatever else has none.
        assert_eq!(k.set("play:stop", "", false), Pick::Done);
        assert_eq!((k.key("play:stop"), k.command("V")), (String::new(), None));
        // One's own key wins over the same default.
        let own = Keys::load(BTreeMap::from([("win:vis".into(), "Alt+F".into())]));
        assert_eq!(own.command("Alt+F"), Some("win:vis"));
        // Broken or unknown saved entries fall back to the default.
        let k = Keys::load(BTreeMap::from([("nope".into(), "Y".into()), ("play:next".into(), "Hyper+".into()), ("jump".into(), "F2".into())]));
        assert_eq!((k.key("play:next"), k.key("jump")), ("B".to_owned(), "F2".to_owned()));
    }

    #[test]
    fn keys_are_written_the_saved_way() {
        let m = ModifiersState::SUPER | ModifiersState::SHIFT;
        assert_eq!(combo(m, &Key::Character("k".into())).as_deref(), Some("Ctrl+Shift+K"));
        assert_eq!(combo(ModifiersState::empty(), &Key::Named(NamedKey::ArrowLeft)).as_deref(), Some("Left"));
        assert_eq!(combo(ModifiersState::CONTROL, &Key::Character("+".into())).as_deref(), Some("Ctrl+="));
        assert_eq!(combo(ModifiersState::SHIFT, &Key::Named(NamedKey::Shift)), None);
        if cfg!(target_os = "macos") {
            assert_eq!(show("Ctrl+Alt+Shift+Z"), "⌥⇧⌘Z");
        } else {
            assert_eq!(show("Ctrl+Shift+Z"), "Ctrl+Shift+Z");
        }
    }
}
