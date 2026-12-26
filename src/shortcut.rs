//! Reading shortcuts from the keyboard and writing them the way the Mac does.

use gpui::Keystroke;

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A key that shortcuts cannot have.
    Unknown,
    /// A key that is needed for typing, without a modifier.
    Bare,
}

/// Turns pressed keys into text like `cmd+shift+KeyA`.
pub fn from_keystroke(key: &Keystroke) -> Result<String, Refusal> {
    let name = &key.key;
    let is_function = name
        .strip_prefix('f')
        .and_then(|n| n.parse().ok())
        .is_some_and(|n: u8| (1..=20).contains(&n));
    let mut letters = name.chars();
    let code = match (letters.next(), letters.next()) {
        _ if is_function => name.to_uppercase(),
        (Some(letter @ 'a'..='z'), None) => format!("Key{}", letter.to_ascii_uppercase()),
        (Some(digit @ '0'..='9'), None) => format!("Digit{digit}"),
        (Some(sign), None) => match sign {
            ',' => "Comma",
            '.' => "Period",
            '/' => "Slash",
            '`' => "Backquote",
            '-' => "Minus",
            '=' => "Equal",
            '[' => "BracketLeft",
            ']' => "BracketRight",
            ';' => "Semicolon",
            '\'' => "Quote",
            '\\' => "Backslash",
            _ => return Err(Refusal::Unknown),
        }
        .into(),
        _ => match name.as_str() {
            "space" => "Space",
            "enter" => "Enter",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            _ => return Err(Refusal::Unknown),
        }
        .into(),
    };
    let keys = key.modifiers;
    if !is_function && !keys.platform && !keys.control && !keys.alt {
        return Err(Refusal::Bare);
    }
    let mut text = String::new();
    for (held, name) in [
        (keys.control, "ctrl+"),
        (keys.alt, "alt+"),
        (keys.shift, "shift+"),
        (keys.platform, "cmd+"),
    ] {
        if held {
            text.push_str(name);
        }
    }
    Ok(text + &code)
}

/// Turns `cmd+shift+KeyA` into `⇧⌘A`.
pub fn label(keys: &str) -> String {
    caps(keys).concat()
}

/// Turns `cmd+shift+KeyA` into `⇧`, `⌘` and `A`, as they are on the keyboard.
pub fn caps(keys: &str) -> Vec<String> {
    let (mut control, mut option, mut shift, mut command) = ("", "", "", "");
    let mut key = String::new();
    for part in keys.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => control = "⌃",
            "alt" | "option" => option = "⌥",
            "shift" => shift = "⇧",
            "cmd" | "super" | "command" => command = "⌘",
            _ => key = name(part),
        }
    }
    let modifiers = [control, option, shift, command].into_iter();
    let modifiers = modifiers.filter(|modifier| !modifier.is_empty());
    modifiers.map(str::to_owned).chain([key]).collect()
}

fn name(code: &str) -> String {
    let plain = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        .unwrap_or(code);
    match plain {
        "Space" => crate::lang::tr("空格", "Space").into(),
        "Enter" => "⏎".into(),
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "ArrowUp" => "↑".into(),
        "ArrowDown" => "↓".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Backquote" => "`".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Backslash" => "\\".into(),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressed_keys_become_shortcuts() {
        let read = |keys| from_keystroke(&Keystroke::parse(keys).unwrap());
        assert_eq!(read("f1"), Ok("F1".into()));
        assert_eq!(read("shift-f3"), Ok("shift+F3".into()));
        assert_eq!(read("cmd-shift-a"), Ok("shift+cmd+KeyA".into()));
        assert_eq!(read("ctrl-4"), Ok("ctrl+Digit4".into()));
        assert_eq!(read("a"), Err(Refusal::Bare));
        assert_eq!(read("shift-a"), Err(Refusal::Bare));
        assert_eq!(read("cmd-tab"), Err(Refusal::Unknown));
    }

    #[test]
    fn modifiers_come_in_the_order_of_the_mac() {
        assert_eq!(label("cmd+shift+KeyA"), "⇧⌘A");
        assert_eq!(label("alt+F1"), "⌥F1");
        assert_eq!(label("super+ctrl+Digit4"), "⌃⌘4");
        assert_eq!(label("F3"), "F3");
        assert_eq!(caps("cmd+shift+KeyA"), ["⇧", "⌘", "A"]);
    }
}
