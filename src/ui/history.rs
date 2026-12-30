//! The command history popup: what the server remembers plus what was run here.

use std::{collections::HashSet, ops::Range, time::Duration};

use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState, MoveDown, MoveUp},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*, px, uniform_list,
};

use super::{dp, scaled};
use crate::{
    shortcuts::RUN_KEY,
    ssh::{self, Session},
};

const ROW_HEIGHT: f32 = 26.;
const WIDTH: f32 = 560.;
const MAX_LIST_HEIGHT: f32 = 340.;
/// Room for a note when there are few or no commands.
const MIN_LIST_HEIGHT: f32 = 78.;
/// What the window needs besides the list: tabs, the command bar, the filter.
const OUTSIDE_LIST: f32 = 190.;
const COPIED_MARK: Duration = Duration::from_millis(1200);

enum State {
    Offline,
    /// Connected, but the popup has not been opened yet.
    Unread(Session),
    Reading(Session),
    Read(Session),
    Failed(Session, String),
}

pub enum HistoryEvent {
    /// Put the command in the command bar without running it.
    Insert(String),
    Run(String),
}

pub struct HistoryView {
    state: State,
    /// Newest first, both of them.
    from_server: Vec<SharedString>,
    from_here: Vec<SharedString>,
    /// Newest last, next to the filter.
    shown: Vec<SharedString>,
    selected: usize,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    reading: Option<Task<()>>,
    /// Shows a check mark until the task ends.
    copied: Option<(SharedString, Task<()>)>,
    _filter_changes: Subscription,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl Focusable for HistoryView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

/// Newest last, each command once, only those containing every word.
fn select(here: &[SharedString], server: &[SharedString], filter: &str) -> Vec<SharedString> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = HashSet::new();
    let mut shown: Vec<SharedString> = here
        .iter()
        .chain(server)
        .filter(|command| seen.insert(*command))
        .filter(|command| {
            let text = command.to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .cloned()
        .collect();
    shown.reverse();
    shown
}

impl HistoryView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(format!("搜索，↑↓ 选择，回车填入，{RUN_KEY}直接运行")));
        let filter_changes = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.refresh(cx),
            InputEvent::PressEnter { secondary, .. } => this.choose(*secondary, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        Self {
            state: State::Offline,
            from_server: Vec::new(),
            from_here: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            filter,
            scroll: UniformListScrollHandle::new(),
            reading: None,
            copied: None,
            _filter_changes: filter_changes,
        }
    }

    pub fn attach(&mut self, session: Session, cx: &mut Context<Self>) {
        self.state = State::Unread(session);
        cx.notify();
    }

    /// The commands stay, to be copied.
    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.state = State::Offline;
        self.reading = None;
        cx.notify();
    }

    /// Starts afresh, and reads the server's history the first time.
    pub fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        self.refresh(cx);
        if matches!(self.state, State::Unread(_)) {
            self.read(cx);
        }
    }

    /// A command that was run in this tab. Kept in memory only.
    pub fn push(&mut self, command: String, cx: &mut Context<Self>) {
        let command = SharedString::from(command);
        self.from_here.retain(|known| *known != command);
        self.from_here.insert(0, command);
        self.refresh(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let session = match &self.state {
            State::Offline => return,
            State::Unread(session)
            | State::Reading(session)
            | State::Read(session)
            | State::Failed(session, _) => session.clone(),
        };
        self.state = State::Reading(session.clone());
        self.reading = Some(cx.spawn(async move |this, cx| {
            let reader = session.clone();
            let Ok(read) = ssh::run(async move { reader.shell_history().await }).await else {
                return;
            };
            // The tab may have been closed meanwhile.
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(commands) => {
                        this.from_server =
                            commands.into_iter().rev().map(SharedString::from).collect();
                        this.state = State::Read(session);
                    }
                    Err(error) => this.state = State::Failed(session, error.to_string()),
                }
                this.refresh(cx);
            });
        }));
        cx.notify();
    }

    fn copy(&mut self, command: SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_MARK).await;
            // The tab may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((command, reset));
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value();
        self.shown = select(&self.from_here, &self.from_server, &filter);
        self.select_row(self.shown.len().saturating_sub(1), ScrollStrategy::Bottom, cx);
    }

    fn select_row(&mut self, index: usize, scroll: ScrollStrategy, cx: &mut Context<Self>) {
        self.selected = index.min(self.shown.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.selected, scroll);
        cx.notify();
    }

    fn choose(&mut self, run: bool, cx: &mut Context<Self>) {
        if let Some(command) = self.shown.get(self.selected) {
            let command = command.to_string();
            cx.emit(if run { HistoryEvent::Run(command) } else { HistoryEvent::Insert(command) });
        }
    }

    fn render_row(&self, index: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let command = self.shown.get(index)?.clone();
        let is_selected = index == self.selected;
        let is_copied = self.copied.as_ref().is_some_and(|(copied, _)| *copied == command);
        // One row each; the tooltip has the whole of a long or multi-line one.
        let line = SharedString::from(command.replace('\n', " ⏎ "));
        let (full, inserted) = (command.clone(), command.clone());
        let (copied, run) = (command.clone(), command);
        Some(
            h_flex()
                .id(("command", index))
                .group("command")
                .w_full()
                .h(scaled(ROW_HEIGHT, cx))
                .pl_3()
                // Clear of the scroll bar.
                .pr_6()
                .gap_1()
                .map(|row| match is_selected {
                    true => row.bg(cx.theme().selection),
                    false => row.hover(|style| style.bg(cx.theme().list_hover)),
                })
                .child(
                    div()
                        .id(("command-text", index))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_size(dp(12.))
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(line)
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(HistoryEvent::Insert(inserted.to_string()));
                        })),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .when(!is_selected && !is_copied, |buttons| {
                            buttons.invisible().group_hover("command", |style| style.visible())
                        })
                        .child(
                            Button::new(("run-command", index))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::Play).text_color(cx.theme().success))
                                .tooltip("运行")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(HistoryEvent::Run(run.to_string()));
                                })),
                        )
                        .child(
                            Button::new(("copy-command", index))
                                .ghost()
                                .xsmall()
                                .icon(if is_copied {
                                    Icon::new(IconName::Check).text_color(cx.theme().success)
                                } else {
                                    Icon::new(IconName::Copy)
                                })
                                .tooltip("复制")
                                .on_click(cx.listener(move |this, _, _, cx| this.copy(copied.clone(), cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn note(&self, cx: &App) -> Option<String> {
        if !self.shown.is_empty() {
            return None;
        }
        Some(match &self.state {
            _ if !self.filter.read(cx).value().trim().is_empty() => "没有匹配的命令".into(),
            State::Offline => "连接后显示历史命令".into(),
            State::Unread(_) | State::Reading(_) => "正在读取…".into(),
            State::Read(_) => "还没有历史命令".into(),
            State::Failed(..) => "没有可显示的命令".into(),
        })
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_reading = matches!(self.state, State::Reading(_));
        let error = match &self.state {
            State::Failed(_, error) => Some(format!("无法读取服务器上的历史：{error}")),
            _ => None,
        };
        let room = window.viewport_size().height - scaled(OUTSIDE_LIST, cx);
        let list_height = (scaled(ROW_HEIGHT, cx) * self.shown.len())
            .max(scaled(MIN_LIST_HEIGHT, cx))
            .min(room.min(scaled(MAX_LIST_HEIGHT, cx)));
        v_flex()
            .w(dp(WIDTH))
            .max_w(window.viewport_size().width - px(16.))
            .child(
                div()
                    .relative()
                    .h(list_height)
                    .child(
                        uniform_list(
                            "commands",
                            self.shown.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.filter_map(|index| this.render_row(index, cx)).collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.scroll),
                    )
                    .vertical_scrollbar(&self.scroll)
                    .children(self.note(cx).map(|note| {
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(note)
                    })),
            )
            .children(error.map(|error| {
                div().px_3().py_1().text_size(dp(12.)).text_color(cx.theme().danger).child(error)
            }))
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    // Before the field, which would move its caret.
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        cx.stop_propagation();
                        this.select_row(this.selected.saturating_sub(1), ScrollStrategy::Nearest, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        cx.stop_propagation();
                        this.select_row(this.selected + 1, ScrollStrategy::Nearest, cx);
                    }))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.filter)
                                .id("history-filter")
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).xsmall()),
                        ),
                    )
                    .child(
                        Button::new("reload-history")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .loading(is_reading)
                            .tooltip("重新读取")
                            .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(commands: &[&str]) -> Vec<SharedString> {
        commands.iter().map(|command| SharedString::from(command.to_string())).collect()
    }

    #[test]
    fn commands_from_here_are_nearest_and_only_once() {
        let shown = select(&list(&["ls", "top"]), &list(&["df -h", "ls", "df -h"]), "");
        assert_eq!(shown, list(&["df -h", "top", "ls"]));
    }

    #[test]
    fn the_filter_wants_every_word_in_any_order() {
        let server = list(&["docker ps -a", "Docker logs web", "ls"]);
        assert_eq!(select(&[], &server, "web docker"), list(&["Docker logs web"]));
    }
}
