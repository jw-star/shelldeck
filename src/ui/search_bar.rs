//! Search in the terminal: a small bar over its top right corner.

use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    Window,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
    },
    div, prelude::*,
};

use super::dp;
use crate::term::TerminalView;

pub struct Closed;

pub struct SearchBar {
    terminal: Entity<TerminalView>,
    input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Closed> for SearchBar {}

impl Focusable for SearchBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl SearchBar {
    pub fn new(terminal: Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("在终端里查找"));
        let subscriptions = vec![
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    this.terminal.update(cx, |terminal, cx| terminal.search(&text, cx));
                }
                // The newest output is at the bottom, so Enter looks further up.
                InputEvent::PressEnter { shift, .. } => this.step(!shift, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            }),
            cx.observe(&terminal, |_, _, cx| cx.notify()),
        ];
        Self { terminal, input, _subscriptions: subscriptions }
    }

    fn step(&mut self, up: bool, cx: &mut Context<Self>) {
        self.terminal.update(cx, |terminal, cx| terminal.search_step(up, cx));
    }

    fn position(&self, cx: &App) -> Option<String> {
        Some(match self.terminal.read(cx).search_position() {
            Some((_, 0)) => "没有找到".into(),
            Some((Some(current), count)) => format!("{current}/{count}"),
            Some((None, count)) => format!("共 {count} 处"),
            None if self.input.read(cx).value().is_empty() => return None,
            None => "内容太长".into(),
        })
    }
}

impl Render for SearchBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .occlude()
            .w(dp(360.))
            .p_1()
            .gap_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .shadow_md()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(true, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(false, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(Closed);
            }))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .id("terminal-search")
                        .small()
                        .appearance(false)
                        .prefix(Icon::new(IconName::Search).xsmall()),
                ),
            )
            .children(self.position(cx).map(|position| {
                div()
                    .flex_none()
                    .text_size(dp(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child(position)
            }))
            .child(
                Button::new("search-up")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronUp)
                    .tooltip("上一处（回车）")
                    .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
            )
            .child(
                Button::new("search-down")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronDown)
                    .tooltip("下一处（⇧回车）")
                    .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
            )
            .child(
                Button::new("search-close")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .tooltip("关闭（Esc）")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            )
    }
}
