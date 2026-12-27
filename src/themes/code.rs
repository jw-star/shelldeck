//! Colors for source code, taken from the terminal's: those are readable on the
//! same background, which tests check.

use alacritty_terminal::vte::ansi::Rgb;
use gpui_kit::component::highlighter::HighlightThemeStyle;
use serde_json::{Map, Value, json};

use super::Look;

/// Positions in the terminal's palette.
const RED: usize = 1;
const GREEN: usize = 2;
const YELLOW: usize = 3;
const BLUE: usize = 4;
const PURPLE: usize = 5;
const CYAN: usize = 6;

const SYNTAX: [(&str, usize); 16] = [
    ("keyword", PURPLE), ("preproc", PURPLE), ("string", GREEN), ("text.literal", GREEN),
    ("string.escape", CYAN), ("string.special", CYAN), ("number", YELLOW), ("boolean", YELLOW),
    ("constant", YELLOW), ("function", BLUE), ("property", BLUE), ("tag", BLUE),
    ("type", CYAN), ("constructor", CYAN), ("attribute", CYAN), ("variable.special", RED),
];

/// The library only fills these in from JSON.
pub fn style(look: &Look) -> serde_json::Result<HighlightThemeStyle> {
    let tone = |value: u32| Value::from(format!("#{value:06x}"));
    let ansi = |index: usize| {
        let Rgb { r, g, b } = look.terminal.ansi[index];
        Value::from(format!("#{r:02x}{g:02x}{b:02x}"))
    };
    let mut syntax: Map<String, Value> =
        SYNTAX.iter().map(|(name, index)| ((*name).to_owned(), json!({ "color": ansi(*index) }))).collect();
    for name in ["comment", "comment.doc", "comment_doc"] {
        syntax.insert(name.to_owned(), json!({ "color": tone(look.tones.faint) }));
    }
    serde_json::from_value(json!({
        "editor.background": tone(look.tones.page),
        "editor.foreground": tone(look.tones.text),
        "editor.active_line.background": tone(look.tones.hover),
        "editor.line_number": tone(look.tones.faint),
        "editor.active_line_number": tone(look.tones.text),
        "syntax": syntax,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::LOOKS;

    #[test]
    fn every_look_colors_code() {
        for look in &LOOKS {
            let style = style(look).unwrap();
            assert!(style.editor_background.is_some(), "{}", look.name);
            for (name, _) in SYNTAX {
                assert!(style.syntax.style(name).is_some_and(|style| style.color.is_some()), "{name}");
            }
            assert!(style.syntax.style("comment").is_some_and(|style| style.color.is_some()));
        }
    }
}
