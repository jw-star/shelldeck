//! The tables behind the rail: one row per port or process, sorted by a click
//! on a heading. Reads only while it is open, can end processes and show their
//! environment.

mod end;
mod environment;
mod ports;
mod processes;

use std::{cmp::Ordering, collections::HashSet, future::Future, ops::Range};

use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Stateful, Task,
    UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, IconName, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*, uniform_list,
};
use tokio::sync::mpsc;

use super::{caption, dp, scaled};
use crate::ssh::{
    self, ConnectError, Session,
    probe::Update,
    processes::{ProcessId, Signal},
};

const ROW_HEIGHT: f32 = 26.;
const END_WIDTH: f32 = 22.;
const TOOLTIP_WIDTH: f32 = 560.;

/// Which table is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Details {
    Network,
    Processes,
}

/// Fixed wording of a table.
pub struct Wording {
    title: &'static str,
    reading: &'static str,
    unsupported: &'static str,
    empty: &'static str,
}

struct CellText {
    text: String,
    is_quiet: bool,
    /// Worth showing in full under the mouse.
    is_long: bool,
}

impl CellText {
    fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), is_quiet: false, is_long: false }
    }

    fn quiet(self, is_quiet: bool) -> Self {
        Self { is_quiet, ..self }
    }

    fn long(self) -> Self {
        Self { is_long: true, ..self }
    }
}

trait ColumnKind: Copy + PartialEq + 'static {
    fn title(self) -> &'static str;
    fn cell(self) -> Div;
    /// For amounts, the first click shows the largest.
    fn starts_descending(self) -> bool;
}

#[allow(private_interfaces, private_bounds)]
pub trait Row: Sized + Send + 'static {
    type Column: ColumnKind;
    const DETAILS: Details;
    const COLUMNS: &'static [Self::Column];
    const FIRST_SORT: Sort<Self::Column>;
    /// Narrower than this, the table scrolls sideways.
    const MIN_WIDTH: f32;
    const WORDING: Wording;

    fn watch(
        session: Session,
    ) -> impl Future<Output = Result<mpsc::Receiver<Update<Self>>, ConnectError>> + Send;
    fn compare(&self, other: &Self, by: Self::Column) -> Ordering;
    /// Keeps equal rows from jumping between updates.
    fn settle(&self, other: &Self) -> Ordering;
    fn cell(&self, column: Self::Column) -> CellText;
    fn process(&self) -> Option<&ProcessId>;
    fn command(&self) -> Option<&str> {
        None
    }
    /// Kernel threads take no signals.
    fn can_end(&self) -> bool {
        self.process().is_some_and(|process| process.pid != 1)
    }
    fn summary(rows: &[Self]) -> String;
    fn note(_: &[Self]) -> Option<&'static str> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sort<C> {
    by: C,
    descending: bool,
}

impl<C: ColumnKind> Sort<C> {
    fn clicked(self, column: C) -> Self {
        let descending =
            if self.by == column { !self.descending } else { column.starts_descending() };
        Self { by: column, descending }
    }

    fn sorted<R: Row<Column = C>>(self, mut rows: Vec<R>) -> Vec<R> {
        rows.sort_by(|a, b| {
            let order = a.compare(b, self.by);
            let order = if self.descending { order.reverse() } else { order };
            order.then_with(|| a.settle(b))
        });
        rows
    }
}

enum State {
    Reading,
    Live,
    /// The rows are old.
    Stopped,
    Unsupported,
    Failed(String),
}

pub struct Closed;

pub struct DetailView<R: Row> {
    session: Session,
    state: State,
    rows: Vec<R>,
    sort: Sort<R::Column>,
    /// Asked to end, no answer yet.
    ending: HashSet<u32>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _watch: Task<()>,
}

impl<R: Row> EventEmitter<Closed> for DetailView<R> {}

impl<R: Row> Focusable for DetailView<R> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl<R: Row> DetailView<R> {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            state: State::Reading,
            rows: Vec::new(),
            sort: R::FIRST_SORT,
            ending: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _watch: Self::watch(session.clone(), cx),
            session,
        }
    }

    fn watch(session: Session, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut updates = match ssh::run(R::watch(session)).await {
                Ok(Ok(updates)) => updates,
                Ok(Err(error)) => {
                    // The table may be closed already.
                    let _ = this.update(cx, |this, cx| {
                        this.state = State::Failed(error.to_string());
                        cx.notify();
                    });
                    return;
                }
                Err(_) => return,
            };
            while let Some(update) = updates.recv().await {
                if this.update(cx, |this, cx| this.apply(update, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.state, State::Unsupported) {
                    this.state = State::Stopped;
                    cx.notify();
                }
            });
        })
    }

    fn apply(&mut self, update: Update<R>, cx: &mut Context<Self>) {
        match update {
            Update::Rows(rows) => {
                self.rows = self.sort.sorted(rows);
                self.state = State::Live;
            }
            Update::Unsupported => self.state = State::Unsupported,
        }
        cx.notify();
    }

    fn sort_by(&mut self, column: R::Column, cx: &mut Context<Self>) {
        self.sort = self.sort.clicked(column);
        self.rows = self.sort.sorted(std::mem::take(&mut self.rows));
        cx.notify();
    }

    fn render_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<R> {
        let summary = match self.state {
            State::Live => R::summary(&self.rows),
            State::Stopped => "已停止更新，下面是最后一次的数据".into(),
            _ => String::new(),
        };
        h_flex()
            .flex_none()
            .h(dp(36.))
            .px_3()
            .gap_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(R::WORDING.title))
            .child(caption(summary, cx).flex_none())
            .child(
                div().flex_1().min_w_0().when_some(R::note(&self.rows), |area, note| {
                    area.child(caption(note, cx).truncate())
                }),
            )
            .child(
                Button::new("close-details")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip("回到终端（Esc）")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            )
    }

    fn render_heading(&self, column: R::Column, cx: &Context<Self>) -> Stateful<Div> {
        let is_active = self.sort.by == column;
        let arrow = if self.sort.descending { " ↓" } else { " ↑" };
        let title = format!("{}{}", column.title(), if is_active { arrow } else { "" });
        column
            .cell()
            .id(column.title())
            .cursor_pointer()
            .when(is_active, |heading| {
                heading.text_color(cx.theme().foreground).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(|style| style.text_color(cx.theme().foreground))
            .child(title)
            .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
    }

    fn render_row(&self, index: usize, is_covered: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let row = self.rows.get(index)?;
        let muted = cx.theme().muted_foreground;
        let cells = R::COLUMNS.iter().map(|column| {
            let CellText { text, is_quiet, is_long } = row.cell(*column);
            let text = SharedString::from(text);
            let cell = column
                .cell()
                .when(is_quiet, |cell| cell.text_color(muted))
                .child(text.clone());
            // Under a dialog, a tooltip would lie on top of it.
            if !is_long || text.is_empty() || is_covered {
                return cell.into_any_element();
            }
            cell.id(column.title())
                .tooltip(move |window, cx| {
                    Tooltip::new(text.clone()).max_w(dp(TOOLTIP_WIDTH)).build(window, cx)
                })
                .into_any_element()
        });
        let is_ending = row.process().is_some_and(|process| self.ending.contains(&process.pid));
        let end = row.process().filter(|_| row.can_end() && !is_ending).map(|process| {
            let process = process.clone();
            Button::new(("end-process", index))
                .ghost()
                .xsmall()
                .icon(IconName::CircleX)
                .tooltip("结束进程")
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Not a click on the row as well.
                    cx.stop_propagation();
                    this.ask_to_end(process.clone(), Signal::Terminate, window, cx);
                }))
        });
        let process = row.process().cloned();
        Some(
            table_row()
                .id(("row", index))
                .h(scaled(ROW_HEIGHT, cx))
                .text_size(dp(12.5))
                .when(is_ending, |row| row.opacity(0.45))
                .hover(|style| style.bg(cx.theme().list_hover))
                .when_some(process, |row, process| {
                    row.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                        this.show_environment(process.clone(), window, cx);
                    }))
                })
                .children(cells)
                .child(div().flex_none().w(dp(END_WIDTH)).children(end))
                .into_any_element(),
        )
    }

    fn row_under_mouse(&self, window: &Window, cx: &App) -> Option<&R> {
        let state = self.scroll.0.borrow();
        let bounds = state.base_handle.bounds();
        let y = window.mouse_position().y - bounds.top() - state.base_handle.offset().y;
        let index = (y / scaled(ROW_HEIGHT, cx)).floor();
        if index < 0. { None } else { self.rows.get(index as usize) }
    }

    fn row_menu(view: &Entity<Self>, menu: PopupMenu, window: &Window, cx: &App) -> PopupMenu {
        let this = view.read(cx);
        let Some(row) = this.row_under_mouse(window, cx) else {
            return menu;
        };
        let Some(process) = row.process() else {
            return menu.label("查不到这个端口的进程");
        };
        let can_end = row.can_end() && !this.ending.contains(&process.pid);
        let end = |label: &'static str, signal: Signal| {
            let (view, process) = (view.clone(), process.clone());
            PopupMenuItem::new(label).disabled(!can_end).on_click(move |_, window, cx| {
                view.update(cx, |this, cx| this.ask_to_end(process.clone(), signal, window, cx));
            })
        };
        let copy = |label: &'static str, text: String| {
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            })
        };
        let environment = {
            let (view, process) = (view.clone(), process.clone());
            PopupMenuItem::new("查看环境变量").on_click(move |_, window, cx| {
                view.update(cx, |this, cx| this.show_environment(process.clone(), window, cx));
            })
        };
        menu.item(environment)
            .separator()
            .item(end("结束进程…", Signal::Terminate))
            .item(end("强制结束…", Signal::Kill).danger())
            .separator()
            .item(copy("复制 PID", process.pid.to_string()))
            .when_some(row.command().filter(|command| !command.is_empty()), |menu, command| {
                menu.item(copy("复制命令行", command.to_owned()))
            })
    }

    fn render_table(&self, cx: &mut Context<Self>) -> impl IntoElement + use<R> {
        let headings: Vec<_> =
            R::COLUMNS.iter().map(|column| self.render_heading(*column, cx)).collect();
        let view = cx.entity();
        div().id("details-sideways").size_full().overflow_x_scroll().child(
            v_flex()
                .h_full()
                .w_full()
                .min_w(dp(R::MIN_WIDTH))
                .child(
                    table_row()
                        .flex_none()
                        .h(dp(26.))
                        .text_size(dp(12.))
                        .text_color(cx.theme().muted_foreground)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .children(headings)
                        .child(div().flex_none().w(dp(END_WIDTH))),
                )
                .child(
                    div()
                        .id("details-rows")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            uniform_list(
                                "details",
                                self.rows.len(),
                                cx.processor(|this, range: Range<usize>, window, cx| {
                                    let is_covered = window.has_active_dialog(cx);
                                    range
                                        .filter_map(|index| this.render_row(index, is_covered, cx))
                                        .collect()
                                }),
                            )
                            .size_full()
                            .when(matches!(self.state, State::Stopped), |list| list.opacity(0.5))
                            .track_scroll(&self.scroll),
                        )
                        .vertical_scrollbar(&self.scroll)
                        .context_menu(move |menu, window, cx| {
                            Self::row_menu(&view, menu, window, cx)
                        }),
                ),
        )
    }

    /// Shown instead of the table.
    fn placeholder(&self) -> Option<String> {
        Some(match &self.state {
            State::Reading => R::WORDING.reading.into(),
            State::Unsupported => R::WORDING.unsupported.into(),
            State::Failed(error) => format!("读取失败：{error}"),
            State::Live | State::Stopped if self.rows.is_empty() => R::WORDING.empty.into(),
            State::Live | State::Stopped => return None,
        })
    }
}

/// A cell of a fixed width.
fn fixed(width: f32) -> Div {
    div().flex_none().w(dp(width)).truncate()
}

fn table_row() -> Div {
    // Room for the scroll bar on the right.
    h_flex().w_full().pl_3().pr_5().gap_3()
}

impl<R: Row> Render for DetailView<R> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.placeholder() {
            Some(text) => div()
                .size_full()
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element(),
            None => self.render_table(cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .bg(cx.theme().background)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(Closed);
                }
            }))
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
