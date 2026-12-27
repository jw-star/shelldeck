//! ShellDeck's look: a watch room. Ink and brass at night, chart paper by day.

use std::rc::Rc;

use gpui_kit::{
    App, SharedString,
    component::theme::{Theme, ThemeConfig, ThemeMode},
};

use crate::term::view::FONT_FAMILY;

struct Tones {
    /// Terminal and list background.
    page: u32,
    /// Sidebar, title bar and file pane.
    rail: u32,
    raised: u32,
    line: u32,
    text: u32,
    faint: u32,
    hover: u32,
    selected: u32,
    primary: u32,
    primary_hover: u32,
    on_primary: u32,
    ring: u32,
    meter: u32,
    good: u32,
    warn: u32,
    bad: u32,
}

const NIGHT: Tones = Tones {
    page: 0x0f171d,
    rail: 0x162129,
    raised: 0x1d2a33,
    line: 0x2a3a45,
    text: 0xd5dde3,
    faint: 0x8fa1ad,
    hover: 0x1f2d37,
    selected: 0x2b4453,
    primary: 0xe8b04b,
    primary_hover: 0xf2c266,
    on_primary: 0x1a1305,
    ring: 0xe8b04b,
    meter: 0x6ba4cf,
    good: 0x7fb685,
    warn: 0xe8b04b,
    bad: 0xe26d5c,
};

const DAY: Tones = Tones {
    page: 0xfafaf6,
    rail: 0xefeee6,
    raised: 0xffffff,
    line: 0xd9d7ca,
    text: 0x1d2b34,
    faint: 0x5c6b74,
    hover: 0xe6e4d9,
    selected: 0xc7dde8,
    primary: 0x1f4a5f,
    primary_hover: 0x2a5e78,
    on_primary: 0xffffff,
    ring: 0xa86a00,
    meter: 0x1f659c,
    good: 0x2f7a45,
    warn: 0xa86a00,
    bad: 0xb23a2c,
};

/// Registers both looks. The library then applies the one for the current mode.
pub fn init(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.light_theme = Rc::new(config("ShellDeck 日", ThemeMode::Light, &DAY));
        theme.dark_theme = Rc::new(config("ShellDeck 夜", ThemeMode::Dark, &NIGHT));
    });
}

fn color(value: u32) -> Option<SharedString> {
    Some(format!("#{value:06x}").into())
}

// The library's config types only allow filling a default in.
#[allow(clippy::field_reassign_with_default)]
fn config(name: &'static str, mode: ThemeMode, tones: &Tones) -> ThemeConfig {
    let mut config = ThemeConfig::default();
    config.name = name.into();
    config.mode = mode;
    config.radius = Some(5);
    config.radius_lg = Some(9);
    config.mono_font_family = Some(FONT_FAMILY.into());
    let colors = &mut config.colors;
    colors.background = color(tones.page);
    colors.foreground = color(tones.text);
    colors.muted = color(tones.rail);
    colors.muted_foreground = color(tones.faint);
    colors.border = color(tones.line);
    colors.input = color(tones.line);
    colors.ring = color(tones.ring);
    colors.caret = color(tones.ring);
    colors.selection = color(tones.selected);
    colors.primary = color(tones.primary);
    colors.primary_hover = color(tones.primary_hover);
    colors.primary_active = color(tones.primary);
    colors.primary_foreground = color(tones.on_primary);
    colors.button_primary = color(tones.primary);
    colors.button_primary_hover = color(tones.primary_hover);
    colors.button_primary_active = color(tones.primary);
    colors.button_primary_foreground = color(tones.on_primary);
    colors.secondary = color(tones.raised);
    colors.secondary_hover = color(tones.hover);
    colors.secondary_active = color(tones.selected);
    colors.secondary_foreground = color(tones.text);
    colors.accent = color(tones.hover);
    colors.accent_foreground = color(tones.text);
    colors.popover = color(tones.raised);
    colors.popover_foreground = color(tones.text);
    colors.list = color(tones.page);
    colors.list_hover = color(tones.hover);
    colors.list_active = color(tones.selected);
    colors.sidebar = color(tones.rail);
    colors.sidebar_border = color(tones.line);
    colors.sidebar_foreground = color(tones.text);
    colors.title_bar = color(tones.rail);
    colors.title_bar_border = color(tones.line);
    colors.drag_border = color(tones.ring);
    colors.drop_target = Some(format!("#{:06x}66", tones.selected).into());
    colors.progress_bar = color(tones.meter);
    colors.info = color(tones.meter);
    colors.success = color(tones.good);
    colors.warning = color(tones.warn);
    colors.danger = color(tones.bad);
    config
}
