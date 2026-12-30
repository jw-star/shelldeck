//! Everything on screen besides the terminal itself.

pub mod command_bar;
pub mod connections;
pub mod cut_name;
pub mod detail;
pub mod editor;
pub mod files;
pub mod format;
pub mod history;
pub mod layout;
pub mod preview;
pub mod search_bar;
pub mod session;
pub mod settings_window;
pub mod theme_menu;
pub mod transfers;
pub mod vitals;
mod window;
pub mod workspace;

pub use window::{refresh_hover, window_options};

use gpui_kit::{App, Div, Pixels, Rems, SharedString, Window, component::ActiveTheme as _, div, prelude::*, px, rems};

use crate::preferences::InterfaceSize;

pub fn init(cx: &mut App) {
    connections::init(cx);
    files::init(cx);
    preview::init(cx);
    workspace::init(cx);
}

/// A length that follows the size of the interface. `value` is in pixels, at
/// the standard size.
pub fn dp(value: f32) -> Rems {
    rems(value / InterfaceSize::Standard.base())
}

/// The same, where a length has to be calculated with. In whole pixels, so
/// that a list is exactly as high as its rows.
pub fn scaled(value: f32, cx: &App) -> Pixels {
    px((value * scale(cx)).round())
}

pub fn scale(cx: &App) -> f32 {
    f32::from(cx.theme().font_size) / InterfaceSize::Standard.base()
}

/// Small capitals-like caption above a block of data.
pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(dp(12.)).text_color(cx.theme().muted_foreground).child(text.into())
}

pub fn notify_error(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::{WindowExt as _, notification::Notification};
    window.push_notification(Notification::error(message), cx);
}

/// The button that agrees.
#[derive(Clone, Copy)]
pub enum Answer {
    /// For what cannot be undone.
    Destroy(&'static str),
    Go(&'static str),
}

/// Asks before doing something.
pub fn confirm(
    title: String,
    detail: String,
    answer: Answer,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    use gpui_kit::component::{WindowExt as _, button::ButtonVariant, dialog::DialogButtonProps};
    let on_confirm = std::rc::Rc::new(on_confirm);
    let (label, variant) = match answer {
        Answer::Destroy(label) => (label, ButtonVariant::Danger),
        Answer::Go(label) => (label, ButtonVariant::Primary),
    };
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let on_confirm = on_confirm.clone();
        dialog
            .title(title.clone())
            .description(detail.clone())
            .button_props(
                DialogButtonProps::default()
                    .ok_text(label)
                    .ok_variant(variant)
                    .cancel_text("取消")
                    .show_cancel(true),
            )
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}

/// Asks before unsaved changes to files are lost.
pub fn confirm_discard(
    names: &[String],
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let title = format!("“{}”有没保存的修改", names.join("”、“"));
    let detail = "放弃后无法恢复。要保留的话，先取消，等它保存到服务器再关闭。";
    confirm(title, detail.into(), Answer::Destroy("放弃修改"), window, cx, on_confirm);
}
