use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// Encode the xterm key sequences expected by readline and full-screen programs.
pub fn key_bytes(stroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = stroke.modifiers;
    if m.platform {
        return None;
    }
    let key = stroke.key.as_str();
    let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let cursor = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(code) = cursor {
        return Some(if modifier != 1 {
            format!("\x1b[1;{modifier}{code}").into_bytes()
        } else if key.starts_with('f') || mode.contains(TermMode::APP_CURSOR) {
            vec![27, b'O', code as u8]
        } else {
            vec![27, b'[', code as u8]
        });
    }

    let number = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(number) = number {
        return Some(if modifier == 1 {
            format!("\x1b[{number}~").into_bytes()
        } else {
            format!("\x1b[{number};{modifier}~").into_bytes()
        });
    }

    let mut bytes = match key {
        "escape" => vec![27],
        "enter" => vec![b'\r'],
        "backspace" => vec![if m.control { 8 } else { 127 }],
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => vec![b'\t'],
        "space" => vec![if m.control { 0 } else { b' ' }],
        _ if m.control => match key.as_bytes() {
            [c @ (b'a'..=b'z' | b'@'..=b'_')] => vec![c & 31],
            [b'?'] => vec![127],
            _ => return None,
        },
        _ => stroke.key_char.as_deref().or_else(|| {
            (key.chars().count() == 1).then_some(key)
        })?.as_bytes().to_vec(),
    };
    if m.alt {
        bytes.insert(0, 27);
    }
    Some(bytes)
}

pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // Disallow embedded terminal commands, including premature bracket closures.
    let text: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readline_and_application_modes() {
        let bytes = |key| key_bytes(&Keystroke::parse(key).unwrap(), TermMode::empty()).unwrap();
        assert_eq!(bytes("enter"), b"\r");
        assert_eq!(bytes("ctrl-c"), [3]);
        assert_eq!(bytes("ctrl-d"), [4]);
        assert_eq!(bytes("alt-b"), b"\x1bb");
        assert_eq!(bytes("left"), b"\x1b[D");
        assert_eq!(bytes("ctrl-left"), b"\x1b[1;5D");
        assert_eq!(bytes("shift-tab"), b"\x1b[Z");
        let up = Keystroke::parse("up").unwrap();
        assert_eq!(key_bytes(&up, TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        let non_ascii = Keystroke { key_char: Some("è".into()), ..Default::default() };
        assert_eq!(key_bytes(&non_ascii, TermMode::empty()).unwrap(), "è".as_bytes());
    }

    #[test]
    fn paste_normalizes_line_endings_and_filters_escape_sequences() {
        assert_eq!(paste("a\r\nb\tc", TermMode::empty()), b"a\rb\tc");
        let bytes = paste("a\x1b[201~\x03\nb", TermMode::BRACKETED_PASTE);
        assert_eq!(bytes, b"\x1b[200~a[201~\nb\x1b[201~");
    }
}
