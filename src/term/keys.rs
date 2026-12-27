//! Keystrokes to the bytes an xterm-256color terminal sends.

use alacritty_terminal::term::TermMode;
use gpui_kit::{Keystroke, Modifiers};

const ESCAPE: u8 = 0x1b;

/// `None` means the key is text and belongs to the input method.
pub fn encode(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return None;
    }
    if let Some(bytes) = encode_named(&keystroke.key, modifiers, mode) {
        return Some(bytes);
    }
    let mut characters = keystroke.key.chars();
    let (Some(character), None) = (characters.next(), characters.next()) else {
        return None;
    };
    if modifiers.control {
        let byte = control_byte(character)?;
        return Some(with_alt(vec![byte], modifiers.alt));
    }
    if modifiers.alt {
        // Option is Meta: `alt-b` moves back a word instead of typing "∫".
        let character = if modifiers.shift { character.to_ascii_uppercase() } else { character };
        return Some(with_alt(character.to_string().into_bytes(), true));
    }
    None
}

fn encode_named(key: &str, modifiers: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let application = mode.contains(TermMode::APP_CURSOR);
    let bytes = match key {
        "enter" => with_alt(vec![b'\r'], modifiers.alt),
        "escape" => with_alt(vec![ESCAPE], modifiers.alt),
        "tab" if modifiers.shift => b"\x1b[Z".to_vec(),
        "tab" => with_alt(vec![b'\t'], modifiers.alt),
        "backspace" if modifiers.control => with_alt(vec![0x08], modifiers.alt),
        "backspace" => with_alt(vec![0x7f], modifiers.alt),
        "space" if modifiers.control => with_alt(vec![0], modifiers.alt),
        "space" if modifiers.alt => with_alt(vec![b' '], true),
        "up" => cursor_key(b'A', modifiers, application),
        "down" => cursor_key(b'B', modifiers, application),
        "right" => cursor_key(b'C', modifiers, application),
        "left" => cursor_key(b'D', modifiers, application),
        "home" => cursor_key(b'H', modifiers, application),
        "end" => cursor_key(b'F', modifiers, application),
        "insert" => tilde_key(2, modifiers),
        "delete" => tilde_key(3, modifiers),
        "pageup" => tilde_key(5, modifiers),
        "pagedown" => tilde_key(6, modifiers),
        "f1" => function_key(b'P', modifiers),
        "f2" => function_key(b'Q', modifiers),
        "f3" => function_key(b'R', modifiers),
        "f4" => function_key(b'S', modifiers),
        "f5" => tilde_key(15, modifiers),
        "f6" => tilde_key(17, modifiers),
        "f7" => tilde_key(18, modifiers),
        "f8" => tilde_key(19, modifiers),
        "f9" => tilde_key(20, modifiers),
        "f10" => tilde_key(21, modifiers),
        "f11" => tilde_key(23, modifiers),
        "f12" => tilde_key(24, modifiers),
        _ => return None,
    };
    Some(bytes)
}

fn with_alt(bytes: Vec<u8>, alt: bool) -> Vec<u8> {
    if alt { [vec![ESCAPE], bytes].concat() } else { bytes }
}

/// xterm's modifier parameter: 1 plus a bit for each modifier.
fn modifier_code(modifiers: Modifiers) -> Option<u8> {
    let bits = u8::from(modifiers.shift)
        | u8::from(modifiers.alt) << 1
        | u8::from(modifiers.control) << 2;
    (bits != 0).then_some(bits + 1)
}

fn cursor_key(letter: u8, modifiers: Modifiers, application: bool) -> Vec<u8> {
    match modifier_code(modifiers) {
        Some(code) => format!("\x1b[1;{code}{}", letter as char).into_bytes(),
        None if application => vec![ESCAPE, b'O', letter],
        None => vec![ESCAPE, b'[', letter],
    }
}

fn function_key(letter: u8, modifiers: Modifiers) -> Vec<u8> {
    cursor_key(letter, modifiers, true)
}

fn tilde_key(number: u8, modifiers: Modifiers) -> Vec<u8> {
    match modifier_code(modifiers) {
        Some(code) => format!("\x1b[{number};{code}~").into_bytes(),
        None => format!("\x1b[{number}~").into_bytes(),
    }
}

fn control_byte(character: char) -> Option<u8> {
    match character.to_ascii_lowercase() {
        letter @ 'a'..='z' => Some(letter as u8 - b'a' + 1),
        '@' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '8' | '?' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &'static str, mode: TermMode) -> Option<Vec<u8>> {
        encode(&Keystroke::parse(key).unwrap(), mode)
    }

    #[test]
    fn plain_text_is_left_to_the_input_method() {
        for key in ["a", "shift-a", "1", "space", "cmd-c"] {
            assert_eq!(press(key, TermMode::NONE), None, "{key}");
        }
    }

    #[test]
    fn control_letters_become_control_codes() {
        assert_eq!(press("ctrl-c", TermMode::NONE), Some(vec![0x03]));
        assert_eq!(press("ctrl-[", TermMode::NONE), Some(vec![0x1b]));
        assert_eq!(press("ctrl-space", TermMode::NONE), Some(vec![0x00]));
    }

    #[test]
    fn arrows_follow_the_cursor_key_mode() {
        assert_eq!(press("up", TermMode::NONE), Some(b"\x1b[A".to_vec()));
        assert_eq!(press("up", TermMode::APP_CURSOR), Some(b"\x1bOA".to_vec()));
        assert_eq!(press("ctrl-right", TermMode::APP_CURSOR), Some(b"\x1b[1;5C".to_vec()));
    }

    #[test]
    fn editing_keys_match_xterm() {
        assert_eq!(press("backspace", TermMode::NONE), Some(vec![0x7f]));
        assert_eq!(press("delete", TermMode::NONE), Some(b"\x1b[3~".to_vec()));
        assert_eq!(press("shift-tab", TermMode::NONE), Some(b"\x1b[Z".to_vec()));
        assert_eq!(press("f1", TermMode::NONE), Some(b"\x1bOP".to_vec()));
        assert_eq!(press("shift-f5", TermMode::NONE), Some(b"\x1b[15;2~".to_vec()));
    }

    #[test]
    fn option_is_meta() {
        assert_eq!(press("alt-b", TermMode::NONE), Some(b"\x1bb".to_vec()));
        assert_eq!(press("alt-shift-b", TermMode::NONE), Some(b"\x1bB".to_vec()));
    }
}
