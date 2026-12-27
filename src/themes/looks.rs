//! The looks to choose from. Nord, Dracula, Gruvbox, Tokyo Night, Solarized and
//! Catppuccin follow the palettes of those names (all MIT); a few of their
//! colors are changed where text would be hard to read.

use super::{Look, Tones};
use crate::term::palette::{self, Palette, hex};

const fn terminal(tones: &Tones, found: u32, ansi: [u32; 16]) -> Palette {
    let mut colors = [hex(0); 16];
    let mut index = 0;
    while index < 16 {
        colors[index] = hex(ansi[index]);
        index += 1;
    }
    Palette {
        foreground: hex(tones.text),
        background: hex(tones.page),
        cursor: hex(tones.ring),
        selection: hex(tones.selected),
        found: hex(found),
        current_match: hex(tones.primary),
        on_current_match: hex(tones.on_primary),
        ansi: colors,
    }
}

/// Ink and brass at night.
pub const NIGHT: Look = Look {
    id: "night",
    name: "ShellDeck 夜",
    is_dark: true,
    tones: Tones {
        page: 0x0f171d, rail: 0x162129, raised: 0x1d2a33, line: 0x2a3a45,
        text: 0xd5dde3, faint: 0x8fa1ad, hover: 0x1f2d37, selected: 0x2b4453,
        primary: 0xe8b04b, primary_hover: 0xf2c266, on_primary: 0x1a1305, ring: 0xe8b04b,
        meter: 0x6ba4cf, good: 0x7fb685, warn: 0xe8b04b, bad: 0xe26d5c,
    },
    terminal: palette::DARK,
};

/// Chart paper by day.
pub const DAY: Look = Look {
    id: "day",
    name: "ShellDeck 日",
    is_dark: false,
    tones: Tones {
        page: 0xfafaf6, rail: 0xefeee6, raised: 0xffffff, line: 0xd9d7ca,
        text: 0x1d2b34, faint: 0x5c6b74, hover: 0xe6e4d9, selected: 0xc7dde8,
        primary: 0x1f4a5f, primary_hover: 0x2a5e78, on_primary: 0xffffff, ring: 0xa86a00,
        meter: 0x1f659c, good: 0x2f7a45, warn: 0xa86a00, bad: 0xb23a2c,
    },
    terminal: palette::LIGHT,
};

const NORD_TONES: Tones = Tones {
    page: 0x2e3440, rail: 0x292e39, raised: 0x3b4252, line: 0x4c566a,
    text: 0xe5e9f0, faint: 0xb1bac9, hover: 0x353c4a, selected: 0x4a5a72,
    primary: 0x88c0d0, primary_hover: 0x9fd0de, on_primary: 0x1f2630, ring: 0x88c0d0,
    meter: 0x81a1c1, good: 0xa3be8c, warn: 0xebcb8b, bad: 0xe0808a,
};
const NORD: Look = Look {
    id: "nord",
    name: "Nord",
    is_dark: true,
    tones: NORD_TONES,
    terminal: terminal(&NORD_TONES, 0x5b5a4a, [
        0x3b4252, 0xd0737c, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
        0x7b88a1, 0xe0808a, 0xb5d0a0, 0xf3dba5, 0x9bb8d3, 0xc8a5c2, 0xa3d1d0, 0xeceff4,
    ]),
};

const DRACULA_TONES: Tones = Tones {
    page: 0x282a36, rail: 0x21222c, raised: 0x343746, line: 0x44475a,
    text: 0xf8f8f2, faint: 0xa9b0cf, hover: 0x313341, selected: 0x4d5170,
    primary: 0xbd93f9, primary_hover: 0xcaa9fa, on_primary: 0x1e1f29, ring: 0xbd93f9,
    meter: 0x8be9fd, good: 0x50fa7b, warn: 0xffb86c, bad: 0xff6e6e,
};
const DRACULA: Look = Look {
    id: "dracula",
    name: "Dracula",
    is_dark: true,
    tones: DRACULA_TONES,
    terminal: terminal(&DRACULA_TONES, 0x5a5636, [
        0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
        0x7585bf, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
    ]),
};

const GRUVBOX_TONES: Tones = Tones {
    page: 0x282828, rail: 0x1d2021, raised: 0x3c3836, line: 0x504945,
    text: 0xebdbb2, faint: 0xbdae93, hover: 0x32302f, selected: 0x5a5046,
    primary: 0xfabd2f, primary_hover: 0xfcd063, on_primary: 0x282828, ring: 0xfabd2f,
    meter: 0x83a598, good: 0xb8bb26, warn: 0xfe8019, bad: 0xfb6a55,
};
const GRUVBOX: Look = Look {
    id: "gruvbox",
    name: "Gruvbox",
    is_dark: true,
    tones: GRUVBOX_TONES,
    terminal: terminal(&GRUVBOX_TONES, 0x5c4a1c, [
        0x3c3836, 0xe0503f, 0x98971a, 0xd79921, 0x5b9aa0, 0xc0779a, 0x689d6a, 0xa89984,
        0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
    ]),
};

const TOKYO_TONES: Tones = Tones {
    page: 0x1a1b26, rail: 0x16161e, raised: 0x24283b, line: 0x3b4261,
    text: 0xc0caf5, faint: 0x9aa5ce, hover: 0x202330, selected: 0x364a82,
    primary: 0x7aa2f7, primary_hover: 0x8fb2fa, on_primary: 0x15161e, ring: 0x7aa2f7,
    meter: 0x7dcfff, good: 0x9ece6a, warn: 0xe0af68, bad: 0xf7768e,
};
const TOKYO: Look = Look {
    id: "tokyo-night",
    name: "Tokyo Night",
    is_dark: true,
    tones: TOKYO_TONES,
    terminal: terminal(&TOKYO_TONES, 0x4a4229, [
        0x2a2e42, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
        0x5f6a96, 0xff899d, 0xb0db85, 0xffc777, 0x9ab8ff, 0xc7a9ff, 0xa4daff, 0xd5dcff,
    ]),
};

const SOLARIZED_TONES: Tones = Tones {
    page: 0xfdf6e3, rail: 0xeee8d5, raised: 0xfffbf0, line: 0xd9d2bc,
    text: 0x415a62, faint: 0x54676e, hover: 0xe6dfc9, selected: 0xcfe0dc,
    primary: 0x1f6fa8, primary_hover: 0x2a80bd, on_primary: 0xffffff, ring: 0xa47a00,
    meter: 0x268bd2, good: 0x6b7a00, warn: 0xa66e00, bad: 0xc62f2c,
};
const SOLARIZED: Look = Look {
    id: "solarized-light",
    name: "Solarized 亮",
    is_dark: false,
    tones: SOLARIZED_TONES,
    terminal: terminal(&SOLARIZED_TONES, 0xf2dfa0, [
        0x073642, 0xc62f2c, 0x6b7a00, 0x8f6c00, 0x1f78b8, 0xc2307a, 0x1f857d, 0x657b83,
        0x586e75, 0xcb4b16, 0x5f7d12, 0xa06a00, 0x2a7fbf, 0x6c71c4, 0x2a8078, 0x33474e,
    ]),
};

const LATTE_TONES: Tones = Tones {
    page: 0xeff1f5, rail: 0xe6e9ef, raised: 0xf9fafc, line: 0xccd0da,
    text: 0x4c4f69, faint: 0x5c5f77, hover: 0xdce0e8, selected: 0xc5d2f5,
    primary: 0x1e66f5, primary_hover: 0x3b7bf7, on_primary: 0xffffff, ring: 0x8839ef,
    meter: 0x1e66f5, good: 0x2f8a1d, warn: 0xb36b00, bad: 0xd20f39,
};
const LATTE: Look = Look {
    id: "catppuccin-latte",
    name: "Catppuccin Latte",
    is_dark: false,
    tones: LATTE_TONES,
    terminal: terminal(&LATTE_TONES, 0xf3e0b5, [
        0x5c5f77, 0xd20f39, 0x2f8a1d, 0xb36b00, 0x1e66f5, 0xc03fa0, 0x147f86, 0x6c6f85,
        0x6c6f85, 0xde293e, 0x3a8f28, 0xa96f10, 0x456eff, 0x8839ef, 0x1a8289, 0x4c4f69,
    ]),
};

/// In the order of the menu: light ones, then dark ones.
pub static LOOKS: [Look; 8] =
    [DAY, SOLARIZED, LATTE, NIGHT, NORD, DRACULA, GRUVBOX, TOKYO];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_look_has_its_own_id_and_name() {
        assert_eq!(LOOKS.iter().map(|look| look.id).collect::<HashSet<_>>().len(), LOOKS.len());
        assert_eq!(LOOKS.iter().map(|look| look.name).collect::<HashSet<_>>().len(), LOOKS.len());
    }

    #[test]
    fn text_is_readable_in_every_look() {
        let mut problems = Vec::new();
        for Look { id, tones, terminal, .. } in &LOOKS {
            let mut check = |what: &str, front: u32, back: u32, least: f64| {
                let contrast = hex(front).contrast(hex(back));
                if contrast < least {
                    problems.push(format!("{id}: {what} {front:06x} on {back:06x}: {contrast:.2}"));
                }
            };
            for back in [tones.page, tones.rail, tones.raised, tones.hover, tones.selected] {
                check("text", tones.text, back, 4.5);
            }
            for back in [tones.page, tones.rail, tones.raised] {
                check("faint", tones.faint, back, 4.5);
                check("good", tones.good, back, 3.);
                check("warn", tones.warn, back, 3.);
                check("bad", tones.bad, back, 3.);
            }
            check("button", tones.on_primary, tones.primary, 4.5);
            // The first is black, which is meant to be close to a dark page.
            for (index, color) in terminal.ansi.iter().enumerate().skip(1) {
                let contrast = color.contrast(terminal.background);
                if contrast < 3. {
                    problems.push(format!("{id}: terminal color {index}: {contrast:.2}"));
                }
            }
            let found = terminal.foreground.contrast(terminal.found);
            if found < 4.5 {
                problems.push(format!("{id}: text on a search result: {found:.2}"));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
