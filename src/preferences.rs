//! What the settings window changes: the same for every tab, from the moment
//! it is chosen, and still there after a restart.

use std::{io, path::PathBuf};

use gpui_kit::{App, Global, SharedString};
use serde::{Deserialize, Serialize};

use crate::{
    files,
    settings::{Settings, SettingsStore},
};

/// Comes with the system.
pub const DEFAULT_FONT: &str = if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" };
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
}

impl Global for Current {}

/// A file that cannot be read means the defaults here; saving reports it.
pub fn init(store: SettingsStore, cx: &mut App) {
    let preferences = store.load().unwrap_or_default().preferences.within_limits();
    let font = installed(&preferences, cx);
    cx.set_global(Current { store, preferences, font });
}

fn installed(preferences: &Preferences, cx: &App) -> SharedString {
    let chosen = preferences.font.as_ref();
    let found = chosen.filter(|font| cx.text_system().all_font_names().contains(font));
    found.map_or(DEFAULT_FONT.into(), |font| font.clone().into())
}

pub fn current(cx: &App) -> &Preferences {
    &cx.global::<Current>().preferences
}

/// The font of the terminal and of code.
pub fn font(cx: &App) -> &SharedString {
    &cx.global::<Current>().font
}

/// Takes effect right away. The error is about remembering it.
pub fn change(cx: &mut App, change: impl FnOnce(Preferences) -> Preferences) -> io::Result<()> {
    let before = current(cx).clone();
    let preferences = change(before.clone()).within_limits();
    if preferences == before {
        return Ok(());
    }
    let font = if preferences.font == before.font { font(cx).clone() } else { installed(&preferences, cx) };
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
    fn values_out_of_range_are_brought_back() {
        let edited: Preferences =
            serde_json::from_str(r#"{"font_size":200,"scrollback":900000000,"cursor":"beam"}"#).unwrap();
        let used = edited.within_limits();
        assert_eq!((used.font_size, used.scrollback), (MAX_FONT_SIZE, MAX_SCROLLBACK));
        assert!(!used.can_grow() && used.can_shrink());
        assert_eq!(used.cursor, CursorShape::Beam);
    }
}
