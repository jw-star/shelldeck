//! What all windows have in common.

use gpui_kit::{InputEvent as _, MouseMoveEvent, Window, WindowOptions, component::TitleBar};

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

/// Call when a click may cover the button it was on, as a question does. Until
/// the mouse moves, the button would keep the text color it has under the mouse.
pub fn refresh_hover(window: &Window) {
    // What covers the button is there after the next frame.
    window.on_next_frame(|window, _| {
        window.on_next_frame(|window, cx| {
            let still = MouseMoveEvent {
                position: window.mouse_position(),
                pressed_button: None,
                modifiers: window.modifiers(),
            };
            window.dispatch_event(still.to_platform_input(), cx);
        });
    });
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::{
        App, Context, Hsla, IntoElement, Render, TestAppContext, blue,
        component::{Root, WindowExt as _},
        div, point, prelude::*, px, red, test::TestWindowExt as _,
    };

    use super::*;
    use crate::ui::confirm_discard;

    /// A button that asks something when it is clicked.
    struct Asking {
        text: Rc<Cell<Option<Hsla>>>,
    }

    /// Takes its color when an icon does, which is before the page is laid out.
    #[derive(IntoElement)]
    struct Probe(Rc<Cell<Option<Hsla>>>);

    impl RenderOnce for Probe {
        fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
            self.0.set(Some(window.text_style().color));
            div()
        }
    }

    impl Render for Asking {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .text_color(blue())
                .child(
                    div()
                        .id("button")
                        .size(px(40.))
                        .hover(|style| style.text_color(red()))
                        .on_click(|_, window, cx| {
                            refresh_hover(window);
                            confirm_discard(&["a".into()], window, cx, |_, _| {});
                        })
                        .child(Probe(self.text.clone())),
                )
        }
    }

    #[gpui_kit::test]
    fn a_covered_button_loses_its_hover_color(cx: &mut TestAppContext) {
        let text = Rc::new(Cell::new(None));
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|_| Asking { text: text.clone() });
            Root::new(view, window, cx)
        });
        let mut cx = gpui_kit::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let middle = point(px(20.), px(20.));
        cx.simulate_mouse_move(middle, None, Default::default());
        assert_eq!(text.get(), Some(red()));
        cx.simulate_click(middle, Default::default());
        for _ in 0..3 {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
            });
            cx.run_until_parked();
        }
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        assert_eq!(text.get(), Some(blue()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_icon_can_be_read() {
        assert_eq!(icon().unwrap().dimensions(), (256, 256));
    }
}
