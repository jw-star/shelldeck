//! The button in the title bar that switches themes.

use gpui_kit::{
    Anchor, IntoElement, Window,
    component::{
        IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    },
    div, prelude::*, px, rgb,
};

use super::{dp, notify_error};
use crate::themes::{self, LOOKS, Look};

pub fn theme_button() -> impl IntoElement {
    Button::new("themes")
        .ghost()
        .small()
        .icon(IconName::Palette)
        .tooltip("主题")
        .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, cx| {
            let chosen = themes::chosen(cx).map(|look| look.id);
            let menu = menu
                .item(
                    PopupMenuItem::new("跟随系统")
                        .checked(chosen.is_none())
                        .on_click(|_, window, cx| choose(None, window, cx)),
                )
                .separator();
            let menu = group(menu, false, chosen).separator();
            group(menu, true, chosen)
        })
}

fn group(menu: PopupMenu, is_dark: bool, chosen: Option<&str>) -> PopupMenu {
    LOOKS.iter().filter(|look| look.is_dark == is_dark).fold(menu, |menu, look| {
        menu.item(
            PopupMenuItem::element(move |_, _| entry(look))
                .checked(chosen == Some(look.id))
                .on_click(move |_, window, cx| choose(Some(look), window, cx)),
        )
    })
}

/// The name, with a sample of the colors at the right.
fn entry(look: &'static Look) -> impl IntoElement {
    let tones = &look.tones;
    let sample = h_flex()
        .flex_none()
        .gap(dp(3.))
        .p(dp(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(tones.line))
        .bg(rgb(tones.page))
        .children(
            [tones.primary, tones.meter, tones.good, tones.bad]
                .map(|color| div().size(dp(7.)).rounded_full().bg(rgb(color))),
        );
    h_flex().w_full().min_w(dp(190.)).justify_between().gap_4().child(look.name).child(sample)
}

fn choose(look: Option<&'static Look>, window: &mut Window, cx: &mut gpui_kit::App) {
    if let Err(error) = themes::choose(look, window, cx) {
        notify_error(format!("主题已切换，但没能保存：{error}"), window, cx);
    }
}
