//! Terminal colors for both appearances.

use alacritty_terminal::{
    term::color::Colors,
    vte::ansi::{Color, NamedColor, Rgb},
};

pub const FOREGROUND: usize = NamedColor::Foreground as usize;
pub const BACKGROUND: usize = NamedColor::Background as usize;
pub const CURSOR: usize = NamedColor::Cursor as usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    /// Behind text a search found.
    pub found: Rgb,
    /// Behind the match the search is at, and the text on it.
    pub current_match: Rgb,
    pub on_current_match: Rgb,
    pub ansi: [Rgb; 16],
}

pub const fn hex(value: u32) -> Rgb {
    Rgb { r: (value >> 16) as u8, g: (value >> 8) as u8, b: value as u8 }
}

/// Night watch: blue-black ink with a brass lamp for the cursor.
pub const DARK: Palette = Palette {
    foreground: hex(0xd5dde3),
    background: hex(0x0f171d),
    cursor: hex(0xe8b04b),
    selection: hex(0x2b4453),
    found: hex(0x55441c),
    current_match: hex(0xe8b04b),
    on_current_match: hex(0x14100a),
    ansi: [
        hex(0x22303a), hex(0xe26d5c), hex(0x7fb685), hex(0xe0b050),
        hex(0x6ba4cf), hex(0xb98bc9), hex(0x5fb8b0), hex(0xbccad3),
        hex(0x5a6f7c), hex(0xf28b7b), hex(0x9ccf9f), hex(0xf0c878),
        hex(0x8fc0e4), hex(0xd0a9dd), hex(0x86d3ca), hex(0xf2f6f8),
    ],
};

/// Day watch: chart paper and ink, every color dark enough to read on it.
pub const LIGHT: Palette = Palette {
    foreground: hex(0x1d2b34),
    background: hex(0xfafaf6),
    cursor: hex(0xa86a00),
    selection: hex(0xc7dde8),
    found: hex(0xf5e3b3),
    current_match: hex(0xe39d1f),
    on_current_match: hex(0x14100a),
    ansi: [
        hex(0x1d2b34), hex(0xb23a2c), hex(0x2f7a45), hex(0x8a6100),
        hex(0x1f659c), hex(0x8a479f), hex(0x12766f), hex(0x5c6b74),
        hex(0x586871), hex(0xc9432f), hex(0x2c8147), hex(0x966800),
        hex(0x2474b3), hex(0x9c54b2), hex(0x127d76), hex(0x33424b),
    ],
};

impl Palette {
    /// `overrides` holds colors the remote program set with OSC 4/10/11.
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Rgb {
        match color {
            Color::Spec(rgb) => rgb,
            Color::Indexed(index) => self.indexed(index.into(), overrides),
            Color::Named(name) => self.indexed(name as usize, overrides),
        }
    }

    pub fn indexed(&self, index: usize, overrides: &Colors) -> Rgb {
        if let Some(rgb) = overrides[index] {
            return rgb;
        }
        match index {
            0..=15 => self.ansi[index],
            16..=231 => cube(index - 16),
            232..=255 => {
                let level = (8 + (index - 232) * 10) as u8;
                Rgb { r: level, g: level, b: level }
            }
            BACKGROUND => self.background,
            CURSOR => self.cursor,
            dim if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                .contains(&dim) =>
            {
                self.dim(self.ansi[dim - NamedColor::DimBlack as usize])
            }
            dim if dim == NamedColor::DimForeground as usize => self.dim(self.foreground),
            _ => self.foreground,
        }
    }

    /// Fades toward the background, so dim text works on light and dark.
    pub fn dim(&self, color: Rgb) -> Rgb {
        let mix = |from: u8, to: u8| ((u16::from(from) * 2 + u16::from(to)) / 3) as u8;
        Rgb {
            r: mix(color.r, self.background.r),
            g: mix(color.g, self.background.g),
            b: mix(color.b, self.background.b),
        }
    }
}

fn cube(index: usize) -> Rgb {
    let level = |step: usize| if step == 0 { 0 } else { (55 + step * 40) as u8 };
    Rgb { r: level(index / 36), g: level(index / 6 % 6), b: level(index % 6) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_256_color_cube_matches_xterm() {
        let none = Colors::default();
        assert_eq!(DARK.indexed(16, &none), hex(0x000000));
        assert_eq!(DARK.indexed(208, &none), hex(0xff8700));
        assert_eq!(DARK.indexed(231, &none), hex(0xffffff));
        assert_eq!(DARK.indexed(244, &none), hex(0x808080));
    }

    #[test]
    fn remote_overrides_win() {
        let mut colors = Colors::default();
        colors[1] = Some(hex(0x123456));
        assert_eq!(DARK.resolve(Color::Indexed(1), &colors), hex(0x123456));
    }

    #[test]
    fn ansi_text_is_readable_on_both_backgrounds() {
        for palette in [&DARK, &LIGHT] {
            for (index, color) in palette.ansi.iter().enumerate().filter(|(i, _)| *i != 0) {
                let contrast = color.contrast(palette.background);
                assert!(contrast >= 3.0, "color {index}: {contrast:.2}");
            }
        }
    }
}
