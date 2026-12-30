//! A name that may be too long for its place, readable in full under the mouse.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    EmptyView, IntoElement, Pixels, SharedString, Window,
    component::{ElementExt as _, tooltip::Tooltip},
    div, prelude::*, px,
};

use super::dp;

/// Rounding in the layout is not a cut.
const TOLERANCE: Pixels = px(0.5);

/// Cuts `name` off where the room ends. `size` is the size it is
/// written in, as for `dp`.
pub fn cut_name(id: impl Into<gpui_kit::ElementId>, name: impl Into<SharedString>, size: f32) -> impl IntoElement {
    let name = name.into();
    let room = Rc::new(Cell::new(Pixels::MAX));
    let drawn = room.clone();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .child(name.clone())
        .on_prepaint(move |bounds, _, _| drawn.set(bounds.size.width))
        .tooltip(move |window, cx| {
            if width(&name, size, window) > room.get() + TOLERANCE {
                Tooltip::new(name.clone()).build(window, cx)
            } else {
                // Nothing that is not on screen already.
                cx.new(|_| EmptyView).into()
            }
        })
}

fn width(name: &str, size: f32, window: &Window) -> Pixels {
    let style = window.text_style();
    // A server allows line breaks in names; a line of text does not.
    let line = SharedString::from(name.replace(['\n', '\r'], " "));
    let run = style.to_run(line.len());
    window.text_system().shape_line(line, dp(size).to_pixels(window.rem_size()), &[run], None).width
}
