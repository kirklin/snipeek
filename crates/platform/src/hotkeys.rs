//! Keys that work whichever app is in front.

use std::collections::HashMap;

use anyhow::{Context, Result};
use async_channel::Receiver;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2::rc::Retained;
use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

/// Where the keys lie on the keyboard, by the names shortcuts use.
#[rustfmt::skip]
const KEYS: [(&str, u16); 74] = [
    ("KeyA", 0), ("KeyS", 1), ("KeyD", 2), ("KeyF", 3), ("KeyH", 4), ("KeyG", 5), ("KeyZ", 6),
    ("KeyX", 7), ("KeyC", 8), ("KeyV", 9), ("KeyB", 11), ("KeyQ", 12), ("KeyW", 13), ("KeyE", 14),
    ("KeyR", 15), ("KeyY", 16), ("KeyT", 17), ("Digit1", 18), ("Digit2", 19), ("Digit3", 20),
    ("Digit4", 21), ("Digit6", 22), ("Digit5", 23), ("Equal", 24), ("Digit9", 25), ("Digit7", 26),
    ("Minus", 27), ("Digit8", 28), ("Digit0", 29), ("BracketRight", 30), ("KeyO", 31),
    ("KeyU", 32), ("BracketLeft", 33), ("KeyI", 34), ("KeyP", 35), ("Enter", 36), ("KeyL", 37),
    ("KeyJ", 38), ("Quote", 39), ("KeyK", 40), ("Semicolon", 41), ("Backslash", 42),
    ("Comma", 43), ("Slash", 44), ("KeyN", 45), ("KeyM", 46), ("Period", 47), ("Space", 49),
    ("Backquote", 50), ("F17", 64), ("F18", 79), ("F19", 80), ("F20", 90), ("F5", 96), ("F6", 97),
    ("F7", 98), ("F3", 99), ("F8", 100), ("F9", 101), ("F11", 103), ("F13", 105), ("F16", 106),
    ("F14", 107), ("F10", 109), ("F12", 111), ("F15", 113), ("F4", 118), ("F2", 120), ("F1", 122),
    ("ArrowLeft", 123), ("ArrowRight", 124), ("ArrowDown", 125), ("ArrowUp", 126), ("Tab", 48),
];

/// The modifiers in the order shortcuts are written in, with the bits the system has for them in
/// its own shortcuts and in events.
const MODIFIERS: [(&str, i64, CGEventFlags); 4] = [
    ("ctrl", 0x1000, CGEventFlags::MaskControl),
    ("alt", 0x800, CGEventFlags::MaskAlternate),
    ("shift", 0x200, CGEventFlags::MaskShift),
    ("cmd", 0x100, CGEventFlags::MaskCommand),
];

/// Who else uses the keys of a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    System,
    OtherApp,
}

/// The shortcuts of macOS that are turned on, in the same words as ours.
pub fn of_the_system() -> Vec<String> {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn CopySymbolicHotKeys(list: *mut *mut NSArray<NSDictionary<NSString, NSNumber>>) -> i32;
    }
    let mut list = std::ptr::null_mut();
    // SAFETY: The call fills in an array that is ours to release, of dictionaries of numbers.
    let list = unsafe {
        if CopySymbolicHotKeys(&mut list) != 0 {
            return Vec::new();
        }
        Retained::from_raw(list)
    };
    let number = |entry: &NSDictionary<NSString, NSNumber>, name: &str| {
        let value = entry.objectForKey(&NSString::from_str(name))?;
        Some(value.as_i64())
    };
    list.iter()
        .flat_map(|list| list.to_vec())
        .filter(|entry| number(entry, "kHISymbolicHotKeyEnabled") == Some(1))
        .filter_map(|entry| {
            let code = number(&entry, "kHISymbolicHotKeyCode")?;
            let held = number(&entry, "kHISymbolicHotKeyModifiers")?;
            let (name, _) = KEYS.iter().find(|(_, key)| i64::from(*key) == code)?;
            // The globe key belongs to function and arrow keys, but makes others another shortcut.
            let is_special = name.starts_with("Arrow") || name.starts_with('F');
            let globe = held & 0x20000 != 0;
            (is_special || !globe).then(|| written(name, |(_, bit, _)| held & bit != 0))
        })
        .collect()
}

/// The keys that are held down now, even those another app has taken for itself.
pub fn held() -> Option<String> {
    const STATE: CGEventSourceStateID = CGEventSourceStateID::HIDSystemState;
    let (name, _) = KEYS
        .iter()
        .find(|(_, code)| CGEventSource::key_state(STATE, *code))?;
    let flags = CGEventSource::flags_state(STATE);
    Some(written(name, |(_, _, flag)| flags.contains(*flag)))
}

/// The keys of an event, unless it is a key that shortcuts cannot have.
pub(crate) fn name(code: u16, held: CGEventFlags) -> Option<String> {
    let (name, _) = KEYS.iter().find(|(_, key)| *key == code)?;
    Some(written(name, |(_, _, flag)| held.contains(*flag)))
}

fn written(key: &str, is_held: impl Fn(&(&str, i64, CGEventFlags)) -> bool) -> String {
    let held = MODIFIERS.iter().filter(|modifier| is_held(modifier));
    let mut text: String = held.map(|(name, ..)| format!("{name}+")).collect();
    text.push_str(key);
    text
}

/// The registered keys, each standing for a command of type `C`.
pub struct Hotkeys<C> {
    manager: GlobalHotKeyManager,
    commands: HashMap<u32, (HotKey, C)>,
}

impl<C: Clone + PartialEq> Hotkeys<C> {
    /// Must be called on the main thread. The receiver gets the ids of pressed keys.
    pub fn new() -> Result<(Self, Receiver<u32>)> {
        let manager = GlobalHotKeyManager::new().context("global keys are not available")?;
        let (sender, receiver) = async_channel::unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = sender.try_send(event.id());
            }
        }));
        Ok((
            Self {
                manager,
                commands: HashMap::new(),
            },
            receiver,
        ))
    }

    /// Gives `command` the keys, written like `cmd+shift+KeyA` or `F1`, beside those it has.
    pub fn add(&mut self, command: C, keys: &str) -> Result<()> {
        let hotkey: HotKey = keys
            .parse()
            .with_context(|| format!("{keys} is not a shortcut"))?;
        self.manager
            .register(hotkey)
            .with_context(|| format!("{keys} is already taken"))?;
        self.commands.insert(hotkey.id(), (hotkey, command));
        Ok(())
    }

    /// Who else has keys that are not registered here.
    pub fn conflict(&self, keys: &str) -> Option<Conflict> {
        let hotkey: HotKey = keys.parse().ok()?;
        let is_same = |used: &String| {
            used.parse()
                .is_ok_and(|used: HotKey| used.id() == hotkey.id())
        };
        if of_the_system().iter().any(is_same) {
            return Some(Conflict::System);
        }
        if self.commands.contains_key(&hotkey.id()) {
            return None;
        }
        if self.manager.register(hotkey).is_err() {
            return Some(Conflict::OtherApp);
        }
        let _ = self.manager.unregister(hotkey);
        None
    }

    /// Takes all keys away from `command`.
    pub fn clear(&mut self, command: &C) {
        self.commands.retain(|_, (hotkey, owner)| {
            let keep = owner != command;
            if !keep {
                let _ = self.manager.unregister(*hotkey);
            }
            keep
        });
    }

    pub fn command(&self, id: u32) -> Option<C> {
        self.commands.get(&id).map(|(_, command)| command.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_is_listed_once_and_is_a_shortcut() {
        for (index, (name, code)) in KEYS.iter().enumerate() {
            assert!(name.parse::<HotKey>().is_ok(), "{name}");
            assert!(
                KEYS[..index].iter().all(|(_, other)| other != code),
                "{name}"
            );
        }
    }

    #[test]
    fn keys_are_written_like_shortcuts() {
        let all = |_: &(&str, i64, CGEventFlags)| true;
        assert_eq!(written("KeyA", all), "ctrl+alt+shift+cmd+KeyA");
        assert_eq!(written("F1", |_| false), "F1");
    }

    #[test]
    fn shortcuts_of_the_system_are_known() {
        let used = of_the_system();
        println!("{used:?}");
        assert!(used.iter().all(|keys| keys.parse::<HotKey>().is_ok()));
    }
}
