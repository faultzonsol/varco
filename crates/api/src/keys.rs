//! GPUI's key names → the W3C `KeyboardEvent.key` / `.code` values Servo takes
//! (`keyboard_types::Key` / `Code` parse these strings).

/// `key` is GPUI's `Keystroke::key` (`"a"`, `"enter"`, `"left"`, `"f5"`),
/// `key_char` the text the keystroke types, if any (`"A"` with shift,
/// `"è"`). Returns `(key, code)`; `None` for keys a page never sees
/// (modifier-only presses).
pub fn w3c(key: &str, key_char: Option<&str>) -> Option<(String, String)> {
    if let Some((named, code)) = named(key) {
        return Some((named.to_owned(), code.to_owned()));
    }
    if matches!(
        key,
        "shift" | "control" | "alt" | "platform" | "function" | "capslock"
    ) {
        return None;
    }
    // The first of the two keys of an «é»: the text comes with the second.
    if key.starts_with("dead_") && key_char.is_none() {
        return Some(("Dead".into(), "Unidentified".into()));
    }
    let code = code_for(key);
    // The typed character wins (shift, dead keys, layouts); a chord with no
    // text (ctrl+a) is its key.
    let text = key_char.filter(|t| !t.is_empty()).unwrap_or(key);
    if text.is_empty() {
        return None;
    }
    Some((text.to_owned(), code))
}

/// The keys whose presses and releases GPUI tells as a change of modifiers, not as keys: a
/// page hears those too, as in any browser. Which of the two Shifts it was, GPUI does
/// not say: the left one.
pub fn modifiers(
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
) -> [(bool, &'static str, &'static str); 4] {
    [
        (ctrl, "Control", "ControlLeft"),
        (shift, "Shift", "ShiftLeft"),
        (alt, "Alt", "AltLeft"),
        (meta, "Meta", "MetaLeft"),
    ]
}

fn named(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "enter" => ("Enter", "Enter"),
        "tab" => ("Tab", "Tab"),
        "backspace" => ("Backspace", "Backspace"),
        "delete" => ("Delete", "Delete"),
        "escape" => ("Escape", "Escape"),
        "space" => (" ", "Space"),
        "left" => ("ArrowLeft", "ArrowLeft"),
        "right" => ("ArrowRight", "ArrowRight"),
        "up" => ("ArrowUp", "ArrowUp"),
        "down" => ("ArrowDown", "ArrowDown"),
        "home" => ("Home", "Home"),
        "end" => ("End", "End"),
        "pageup" => ("PageUp", "PageUp"),
        "pagedown" => ("PageDown", "PageDown"),
        "insert" => ("Insert", "Insert"),
        "f1" => ("F1", "F1"),
        "f2" => ("F2", "F2"),
        "f3" => ("F3", "F3"),
        "f4" => ("F4", "F4"),
        "f5" => ("F5", "F5"),
        "f6" => ("F6", "F6"),
        "f7" => ("F7", "F7"),
        "f8" => ("F8", "F8"),
        "f9" => ("F9", "F9"),
        "f10" => ("F10", "F10"),
        "f11" => ("F11", "F11"),
        "f12" => ("F12", "F12"),
        _ => return None,
    })
}

/// The physical key, as near as GPUI's (layout-mapped) name tells it.
fn code_for(key: &str) -> String {
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return "Unidentified".into();
    };
    match c {
        'a'..='z' => format!("Key{}", c.to_ascii_uppercase()),
        '0'..='9' => format!("Digit{c}"),
        '-' => "Minus".into(),
        '=' => "Equal".into(),
        '[' => "BracketLeft".into(),
        ']' => "BracketRight".into(),
        '\\' => "Backslash".into(),
        ';' => "Semicolon".into(),
        '\'' => "Quote".into(),
        ',' => "Comma".into(),
        '.' => "Period".into(),
        '/' => "Slash".into(),
        '`' => "Backquote".into(),
        _ => "Unidentified".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, ch: Option<&str>) -> Option<(String, String)> {
        w3c(key, ch)
    }

    #[test]
    fn letters_take_the_typed_character() {
        assert_eq!(pair("a", Some("a")), Some(("a".into(), "KeyA".into())));
        assert_eq!(pair("a", Some("A")), Some(("A".into(), "KeyA".into())));
        // ctrl+a types nothing: the key itself.
        assert_eq!(pair("a", None), Some(("a".into(), "KeyA".into())));
        assert_eq!(pair("7", Some("/")), Some(("/".into(), "Digit7".into())));
    }

    #[test]
    fn accents_and_layout_characters_pass_through() {
        assert_eq!(
            pair("è", Some("è")),
            Some(("è".into(), "Unidentified".into()))
        );
        assert_eq!(pair("'", Some("?")), Some(("?".into(), "Quote".into())));
    }

    #[test]
    fn named_keys_map_to_w3c_names() {
        assert_eq!(pair("enter", None), Some(("Enter".into(), "Enter".into())));
        assert_eq!(
            pair("left", None),
            Some(("ArrowLeft".into(), "ArrowLeft".into()))
        );
        assert_eq!(pair("space", Some(" ")), Some((" ".into(), "Space".into())));
        assert_eq!(pair("f5", None), Some(("F5".into(), "F5".into())));
        assert_eq!(
            pair("backspace", None),
            Some(("Backspace".into(), "Backspace".into()))
        );
    }

    #[test]
    fn modifier_presses_are_not_keys() {
        assert_eq!(pair("shift", None), None);
        assert_eq!(pair("control", None), None);
    }
}
