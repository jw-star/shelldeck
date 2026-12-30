//! What the settings window changes: the same for every tab, from the moment
//! it is chosen, and still there after a restart.

use std::{io, path::PathBuf};

use gpui_kit::{App, Global, SharedString};
use serde::{Deserialize, Serialize};

use crate::{
    files,
    settings::{Settings, SettingsStore},
};

/// The first that is installed is the default. macOS and Windows come with theirs.
const DEFAULT_FONTS: &[&str] = if cfg!(target_os = "macos") {
    &["Menlo"]
} else if cfg!(windows) {
    &["Consolas"]
} else {
    &["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono", "Adwaita Mono", "Ubuntu Mono"]
};
/// Always there, but not monospaced.
const ANY_FONT: &str = ".SystemUIFont";
pub const DEFAULT_FONT_SIZE: u8 = 13;
const MIN_FONT_SIZE: u8 = 9;
const MAX_FONT_SIZE: u8 = 28;
const MAX_SCROLLBACK: usize = 50_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineSpacing {
    Tight,
    #[default]
    Normal,
    Loose,
}

impl LineSpacing {
    /// Height of a line, for text of size 1.
    pub fn factor(self) -> f32 {
        match self {
            Self::Tight => 1.2,
            Self::Normal => 1.35,
            Self::Loose => 1.6,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    #[default]
    Block,
    Beam,
    Underline,
}

/// Of everything but the terminal and the files shown in its place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceSize {
    Small,
    #[default]
    Standard,
    Large,
}

impl InterfaceSize {
    /// Everything else is in proportion to this.
    pub fn base(self) -> f32 {
        match self {
            // Any smaller, and captions are hard to read.
            Self::Small => 15.,
            Self::Standard => 16.,
            Self::Large => 18.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// None is the one that comes with the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    pub font_size: u8,
    pub line_spacing: LineSpacing,
    pub cursor: CursorShape,
    pub copy_on_select: bool,
    /// Lines, in tabs opened from now on.
    pub scrollback: usize,
    pub interface_size: InterfaceSize,
    /// None is the system's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_folder: Option<PathBuf>,
    /// Every day, by itself.
    pub check_updates: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            font: None,
            font_size: DEFAULT_FONT_SIZE,
            line_spacing: LineSpacing::default(),
            cursor: CursorShape::default(),
            copy_on_select: false,
            scrollback: 10_000,
            interface_size: InterfaceSize::default(),
            download_folder: None,
            check_updates: true,
        }
    }
}

impl Preferences {
    /// The file may have been edited by hand.
    fn within_limits(self) -> Self {
        Self {
            font_size: self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            scrollback: self.scrollback.min(MAX_SCROLLBACK),
            ..self
        }
    }

    pub fn can_shrink(&self) -> bool {
        self.font_size > MIN_FONT_SIZE
    }

    pub fn can_grow(&self) -> bool {
        self.font_size < MAX_FONT_SIZE
    }

    pub fn downloads(&self) -> PathBuf {
        self.download_folder.clone().unwrap_or_else(files::downloads_dir)
    }
}

pub struct Current {
    store: SettingsStore,
    preferences: Preferences,
    /// The chosen font if it is installed. A fallback would not be monospaced.
    font: SharedString,
    default_font: SharedString,
}

impl Global for Current {}

/// A file that cannot be read means the defaults here; saving reports it.
pub fn init(store: SettingsStore, cx: &mut App) {
    let preferences = store.load().unwrap_or_default().preferences.within_limits();
    let default_font = default_font_of(|| cx.text_system().all_font_names());
    let font = installed(&preferences, &default_font, cx);
    cx.set_global(Current { store, preferences, font, default_font });
}

/// Listing the fonts takes a while, so it is only done where there is a choice.
fn default_font_of(installed: impl FnOnce() -> Vec<String>) -> SharedString {
    if let [only] = DEFAULT_FONTS {
        return (*only).into();
    }
    first_installed(DEFAULT_FONTS, &installed()).into()
}

fn first_installed(wanted: &[&'static str], installed: &[String]) -> &'static str {
    let is_installed = |font: &&&str| installed.iter().any(|name| name == **font);
    wanted.iter().find(is_installed).copied().unwrap_or(ANY_FONT)
}

fn installed(preferences: &Preferences, default: &SharedString, cx: &App) -> SharedString {
    let chosen = preferences.font.as_ref();
    let found = chosen.filter(|font| cx.text_system().all_font_names().contains(font));
    found.map_or(default.clone(), |font| font.clone().into())
}

pub fn current(cx: &App) -> &Preferences {
    &cx.global::<Current>().preferences
}

/// The font of the terminal and of code.
pub fn font(cx: &App) -> &SharedString {
    &cx.global::<Current>().font
}

/// What the terminal uses until another font is chosen.
pub fn default_font(cx: &App) -> &SharedString {
    &cx.global::<Current>().default_font
}

/// Takes effect right away. The error is about remembering it.
pub fn change(cx: &mut App, change: impl FnOnce(Preferences) -> Preferences) -> io::Result<()> {
    let before = current(cx).clone();
    let preferences = change(before.clone()).within_limits();
    if preferences == before {
        return Ok(());
    }
    let font = if preferences.font == before.font {
        font(cx).clone()
    } else {
        installed(&preferences, default_font(cx), cx)
    };
    let state = cx.global_mut::<Current>();
    state.preferences = preferences.clone();
    state.font = font;
    let saved = state.store.update(|settings| Settings { preferences, ..settings });
    crate::themes::refresh(cx);
    saved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_font_is_one_that_is_there() {
        let installed = ["Cantarell", "Liberation Mono", "Noto Sans Mono"].map(String::from);
        let wanted = ["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"];
        assert_eq!(first_installed(&wanted, &installed), "Noto Sans Mono");
        assert_eq!(first_installed(&wanted, &installed[..1]), ANY_FONT);
    }

    #[test]
    fn values_out_of_range_are_brought_back() {
        let edited: Preferences =
            serde_json::from_str(r#"{"font_size":200,"scrollback":900000000,"cursor":"beam"}"#).unwrap();
        let used = edited.within_limits();
        assert_eq!((used.font_size, used.scrollback), (MAX_FONT_SIZE, MAX_SCROLLBACK));
        assert!(!used.can_grow() && used.can_shrink());
        assert_eq!(used.cursor, CursorShape::Beam);
    }
}
