//! The bar under the terminal: a command line, its history, and a few tools.

use gpui_kit::{
    Anchor, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
    component::{
        ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, MoveUp},
        popover::Popover,
    },
    div, prelude::*,
};

use super::{
    dp,
    history::{HistoryEvent, HistoryView},
    layout::Layout,
};
use crate::{shortcuts, ssh::Session};

pub enum CommandBarEvent {
    /// Run this in the terminal. Empty is a bare Enter.
    Send(String),
    /// Put this on the terminal's prompt; it does not fit on one line.
    Insert(String),
    Run(String),
    FocusTerminal,
    ToggleSearch,
}

pub struct CommandBar {
    layout: Entity<Layout>,
    input: Entity<InputState>,
    history: Entity<HistoryView>,
    is_history_open: bool,
    pub is_searching: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CommandBarEvent> for CommandBar {}

impl Focusable for CommandBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl CommandBar {
    pub fn new(layout: Entity<Layout>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("命令输入（回车发送，↑ 历史，Esc 回到终端）")
        });
        let history = cx.new(|cx| HistoryView::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(&input, |_, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    cx.emit(CommandBarEvent::Send(input.read(cx).value().to_string()));
                }
            }),
            cx.subscribe_in(&history, window, |this, _, event, window, cx| {
                this.is_history_open = false;
                match event {
                    HistoryEvent::Insert(command) if command.contains('\n') => {
                        cx.emit(CommandBarEvent::Insert(command.clone()));
                    }
                    HistoryEvent::Insert(command) => {
                        this.input.update(cx, |input, cx| {
                            input.set_value(command.clone(), window, cx);
                            input.focus(window, cx);
                        });
                    }
                    HistoryEvent::Run(command) => cx.emit(CommandBarEvent::Run(command.clone())),
                }
                cx.notify();
            }),
            cx.observe(&layout, |_, _, cx| cx.notify()),
        ];
        Self {
            layout,
            input,
            history,
            is_history_open: false,
            is_searching: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn attach(&mut self, session: Session, cx: &mut Context<Self>) {
        self.history.update(cx, |history, cx| history.attach(session, cx));
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.history.update(cx, |history, cx| history.detach(cx));
    }

    /// Adds a command that was run in this tab to the history.
    pub fn remember(&mut self, command: String, cx: &mut Context<Self>) {
        self.history.update(cx, |history, cx| history.push(command, cx));
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_history_open(!self.is_history_open, window, cx);
    }

    fn set_history_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open && !self.is_history_open {
            self.history.update(cx, |history, cx| history.opened(window, cx));
        }
        self.is_history_open = open;
        cx.notify();
    }

    fn render_history(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bar = cx.entity().downgrade();
        let history = self.history.clone();
        Popover::new("history-popup")
            .anchor(Anchor::BottomRight)
            .p_0()
            .overflow_hidden()
            .open(self.is_history_open)
            .track_focus(&self.history.focus_handle(cx))
            .on_open_change(move |open, window, cx| {
                // The tab may be closing.
                let _ = bar.update(cx, |bar, cx| bar.set_history_open(*open, window, cx));
            })
            .trigger(Button::new("history").small().outline().label("历史").tooltip(shortcuts::HISTORY.tip("历史命令")))
            .content(move |_, _, _| history.clone())
    }
}

impl Render for CommandBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_full_screen = self.layout.read(cx).is_full_screen();
        let show_files = self.layout.read(cx).show_files;
        let history = self.render_history(cx);
        div().flex_none().w_full().px_2().pb_2().bg(cx.theme().background).child(
            h_flex()
                .w_full()
                .h(dp(36.))
                .pl_1()
                .pr_2()
                .gap_1()
                .rounded(cx.theme().radius_lg)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                            cx.stop_propagation();
                            this.set_history_open(true, window, cx);
                        }))
                        .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                            cx.stop_propagation();
                            cx.emit(CommandBarEvent::FocusTerminal);
                        }))
                        .child(
                            Input::new(&self.input)
                                .id("command-input")
                                .small()
                                .appearance(false)
                                .font_family(cx.theme().mono_font_family.clone()),
                        ),
                )
                .child(history)
                .child(
                    Button::new("find")
                        .ghost()
                        .small()
                        .icon(IconName::Search)
                        .selected(self.is_searching)
                        .tooltip(shortcuts::FIND.tip("在终端里查找"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(CommandBarEvent::ToggleSearch))),
                )
                .child(
                    Button::new("hide-bar")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronDown)
                        .tooltip(shortcuts::BAR.tip("隐藏底栏"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.emit(CommandBarEvent::FocusTerminal);
                            this.layout.update(cx, |layout, cx| layout.toggle_bar(cx));
                        })),
                )
                .child(
                    Button::new("bar-toggle-files")
                        .ghost()
                        .small()
                        .icon(IconName::PanelBottom)
                        .selected(show_files)
                        .tooltip(shortcuts::FILES.tip(if show_files { "隐藏文件区" } else { "显示文件区" }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.layout.update(cx, |layout, cx| layout.toggle_files(cx));
                        })),
                )
                .child(
                    Button::new("full-screen")
                        .ghost()
                        .small()
                        .icon(Icon::new(if is_full_screen {
                            IconName::Minimize
                        } else {
                            IconName::Maximize
                        }))
                        .tooltip(shortcuts::FULL_SCREEN.tip(if is_full_screen { "退出全屏" } else { "终端全屏" }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.layout.update(cx, |layout, cx| layout.toggle_full_screen(window, cx));
                        })),
                ),
        )
    }
}
