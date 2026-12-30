//! What all windows have in common.

use gpui_kit::{WindowOptions, component::TitleBar};

/// The name of the desktop entry, without which the window has no icon.
const APP_ID: &str = "shelldeck";

/// For windows that draw their own title bar.
pub fn window_options() -> WindowOptions {
    let options = WindowOptions { app_id: Some(APP_ID.into()), ..TitleBar::window_options() };
    #[cfg(target_os = "linux")]
    let options = WindowOptions {
        // The desktop would draw a second title bar.
        window_decorations: Some(gpui_kit::WindowDecorations::Client),
        icon: icon(),
        ..options
    };
    options
}

/// For X11, where a program that is not installed has no other icon.
#[cfg(target_os = "linux")]
fn icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let icon = image::load_from_memory(include_bytes!("../../assets/ShellDeck.png")).ok()?;
    Some(std::sync::Arc::new(icon.into_rgba8()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn the_icon_can_be_read() {
        assert_eq!(super::icon().unwrap().dimensions(), (256, 256));
    }
}
