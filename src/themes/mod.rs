//! Colors of the window and the terminal, and the choice between them.

mod code;
mod looks;

use std::rc::Rc;

use gpui_kit::{
    App, Global, SharedString, Window, WindowAppearance,
    component::{
        ActiveTheme as _,
        theme::{Theme, ThemeConfig, ThemeMode},
    },
};

pub use looks::LOOKS;

use crate::{
    preferences,
    settings::{Settings, SettingsStore},
    term::palette::Palette,
};

/// Colors of everything but the terminal.
#[derive(Clone, Debug)]
pub struct Tones {
    /// Terminal and list background.
    pub page: u32,
    /// Sidebar, title bar and file pane.
    pub rail: u32,
    pub raised: u32,
    pub line: u32,
    pub text: u32,
    pub faint: u32,
    pub hover: u32,
    pub selected: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub on_primary: u32,
    pub ring: u32,
    pub meter: u32,
    pub good: u32,
    pub warn: u32,
    pub bad: u32,
}

#[derive(Clone, Debug)]
pub struct Look {
    /// Goes into the settings file.
    pub id: &'static str,
    pub name: &'static str,
    pub is_dark: bool,
    pub tones: Tones,
    pub terminal: Palette,
}

struct Chosen {
    store: SettingsStore,
    /// `None` follows the system.
    look: Option<&'static Look>,
}

impl Global for Chosen {}

/// By its id, as it is saved.
pub fn find(id: &str) -> Option<&'static Look> {
    LOOKS.iter().find(|look| look.id == id)
}

/// Uses the saved choice. A file that cannot be read means the default here;
/// saving reports the problem and leaves the file alone.
pub fn init(store: SettingsStore, cx: &mut App) {
    let settings = store.load().unwrap_or_default();
    let look = settings.theme.as_deref().and_then(find);
    cx.set_global(Chosen { store, look });
    let appearance = cx.window_appearance();
    apply(appearance, cx);
}

/// The choice in the menu; `None` follows the system.
pub fn chosen(cx: &App) -> Option<&'static Look> {
    cx.global::<Chosen>().look
}

/// What is on screen.
pub fn current(cx: &App) -> &'static Look {
    let fallback = if cx.theme().is_dark() { &looks::NIGHT } else { &looks::DAY };
    cx.try_global::<Chosen>().and_then(|chosen| chosen.look).unwrap_or(fallback)
}

/// Switches right away. The error is about remembering it.
pub fn choose(look: Option<&'static Look>, window: &Window, cx: &mut App) -> std::io::Result<()> {
    cx.global_mut::<Chosen>().look = look;
    apply(window.appearance(), cx);
    let store = &cx.global::<Chosen>().store;
    let theme = look.map(|look| look.id.to_owned());
    store.update(|settings| Settings { theme, ..settings })
}

/// Call when the system switches between light and dark.
pub fn system_changed(window: &Window, cx: &mut App) {
    if chosen(cx).is_none() {
        apply(window.appearance(), cx);
        cx.refresh_windows();
    }
}

/// Call when the preferences have changed.
pub fn refresh(cx: &mut App) {
    let appearance = cx.window_appearance();
    apply(appearance, cx);
    cx.refresh_windows();
}

fn apply(system: WindowAppearance, cx: &mut App) {
    let look = chosen(cx);
    let (day, night) = match look {
        Some(look) => (look, look),
        None => (&looks::DAY, &looks::NIGHT),
    };
    let sized = |mut config: ThemeConfig| {
        let preferences = preferences::current(cx);
        config.font_size = Some(preferences.interface_size.base());
        config.mono_font_family = Some(preferences::font(cx).clone());
        config.mono_font_size = Some(preferences.font_size.into());
        Rc::new(config)
    };
    let (light, dark) = (sized(config(day, ThemeMode::Light)), sized(config(night, ThemeMode::Dark)));
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    let mode = match look {
        Some(look) if look.is_dark => ThemeMode::Dark,
        Some(_) => ThemeMode::Light,
        None => system.into(),
    };
    // Loads the theme registered for the mode, even if the mode stays the same.
    Theme::change(mode, None, cx);
}

fn color(value: u32) -> Option<SharedString> {
    Some(format!("#{value:06x}").into())
}

// The library's config types only allow filling a default in.
#[allow(clippy::field_reassign_with_default)]
fn config(look: &Look, mode: ThemeMode) -> ThemeConfig {
    let tones = &look.tones;
    let mut config = ThemeConfig::default();
    config.name = look.name.into();
    config.mode = mode;
    config.radius = Some(5);
    config.radius_lg = Some(9);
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
    // Tests cover every look; without it, code shows in the library's colors.
    config.highlight = code::style(look).ok();
    config
}
