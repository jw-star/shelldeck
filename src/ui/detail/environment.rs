//! The environment variables of one process, in a dialog.

use std::ops::Range;

use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, Focusable as _, IntoElement, Render,
    SharedString, Subscription, Task, UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*, uniform_list,
};

use super::{DetailView, Row, TOOLTIP_WIDTH};
use crate::{
    ssh::{self, Session, environment::Variable, processes::ProcessId},
    ui::{caption, dp, scale, scaled, vitals::COPIED_MARK},
};

const WIDTH: f32 = 720.;
const ROW_HEIGHT: f32 = 26.;
const NAME_WIDTH: f32 = 220.;
const MAX_LIST_HEIGHT: f32 = 416.;
/// What the window needs besides the list: the title, the filter, margins.
const OUTSIDE_LIST: f32 = 260.;

enum State {
    Reading,
    Read(Vec<Variable>),
    Failed(String),
}

#[derive(Clone, PartialEq)]
enum Copied {
    Value(SharedString),
    All,
}

struct EnvironmentView {
    state: State,
    /// Those the filter lets through, by their place among all.
    shown: Vec<usize>,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    /// Shows a check mark until the task ends.
    copied: Option<(Copied, Task<()>)>,
    _reading: Task<()>,
    _filter_changes: Subscription,
}

/// Those with every word in their name or value.
fn select(variables: &[Variable], filter: &str) -> Vec<usize> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let matches = |variable: &Variable| {
        let text = format!("{}={}", variable.name, variable.value).to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    (0..variables.len()).filter(|index| matches(&variables[*index])).collect()
}

/// `NAME=value`, one per line.
fn as_text(variables: &[Variable], shown: &[usize]) -> String {
    let lines = shown.iter().filter_map(|index| variables.get(*index));
    lines.map(|variable| format!("{}={}\n", variable.name, variable.value)).collect()
}

fn one_line(text: &str) -> String {
    text.replace('\n', " ⏎ ").chars().map(|char| if char.is_control() { ' ' } else { char }).collect()
}

impl EnvironmentView {
    fn new(session: Session, process: ProcessId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称或值"));
        let filter_changes = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh(cx);
            }
        });
        let reading = cx.spawn(async move |this, cx| {
            let result = ssh::run(async move { session.environment(&process).await }).await;
            // Fails when the dialog was closed meanwhile.
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(Ok(variables)) => State::Read(variables),
                    Ok(Err(error)) => State::Failed(error.to_string()),
                    Err(_) => State::Failed("读取时出错，没有得到结果".into()),
                };
                this.refresh(cx);
            });
        });
        Self {
            state: State::Reading,
            shown: Vec::new(),
            filter,
            scroll: UniformListScrollHandle::new(),
            copied: None,
            _reading: reading,
            _filter_changes: filter_changes,
        }
    }

    fn variables(&self) -> &[Variable] {
        match &self.state {
            State::Read(variables) => variables,
            State::Reading | State::Failed(_) => &[],
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value();
        self.shown = select(self.variables(), &filter);
        cx.notify();
    }

    fn copy(&mut self, text: String, what: Copied, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let unmark = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_MARK).await;
            // The dialog may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((what, unmark));
        cx.notify();
    }

    fn copy_icon(&self, what: &Copied, cx: &App) -> Icon {
        if self.copied.as_ref().is_some_and(|(copied, _)| copied == what) {
            Icon::new(IconName::Check).text_color(cx.theme().success)
        } else {
            Icon::new(IconName::Copy)
        }
    }

    fn render_row(&self, index: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let variable = self.variables().get(*self.shown.get(index)?)?;
        let name = SharedString::from(one_line(&variable.name));
        let (full, copied) = (SharedString::from(&variable.value), variable.value.clone());
        let what = Copied::Value(name.clone());
        let is_copied = self.copied.as_ref().is_some_and(|(copied, _)| *copied == what);
        let icon = self.copy_icon(&what, cx);
        let value = div()
            .id(("variable-value", index))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(cx.theme().muted_foreground)
            .child(one_line(&variable.value))
            .when(!full.is_empty(), |value| {
                value.tooltip(move |window, cx| {
                    Tooltip::new(full.clone()).max_w(dp(TOOLTIP_WIDTH)).build(window, cx)
                })
            });
        Some(
            h_flex()
                .id(("variable", index))
                .group("variable")
                .w_full()
                .h(scaled(ROW_HEIGHT, cx))
                .pl_2()
                // Clear of the scroll bar.
                .pr_5()
                .gap_3()
                .text_size(dp(12.))
                .font_family(cx.theme().mono_font_family.clone())
                .hover(|style| style.bg(cx.theme().list_hover))
                .child(div().flex_none().w(dp(NAME_WIDTH)).truncate().child(name))
                .child(value)
                .child(
                    div()
                        .flex_none()
                        .when(!is_copied, |button| {
                            button.invisible().group_hover("variable", |style| style.visible())
                        })
                        .child(
                            Button::new(("copy-variable", index))
                                .ghost()
                                .xsmall()
                                .icon(icon)
                                .tooltip("复制值")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy(copied.clone(), what.clone(), cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Shown instead of the variables.
    fn note(&self) -> Option<String> {
        match &self.state {
            State::Reading => Some("正在读取环境变量…".into()),
            State::Failed(error) => Some(error.clone()),
            State::Read(variables) if variables.is_empty() => Some("这个进程没有环境变量".into()),
            State::Read(_) if self.shown.is_empty() => Some("没有匹配的环境变量".into()),
            State::Read(_) => None,
        }
    }

    fn render_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_filtered = self.shown.len() < self.variables().len();
        h_flex()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.filter)
                        .id("environment-filter")
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).xsmall()),
                ),
            )
            .child(
                Button::new("copy-environment")
                    .small()
                    .icon(self.copy_icon(&Copied::All, cx))
                    .label(if is_filtered { "复制搜索结果" } else { "复制全部" })
                    .disabled(self.shown.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy(as_text(this.variables(), &this.shown), Copied::All, cx);
                    })),
            )
    }
}

impl Render for EnvironmentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = f32::from(window.viewport_size().height) / scale(cx) - OUTSIDE_LIST;
        let count = self.variables().len();
        v_flex()
            .gap_2()
            .child(self.render_bar(cx))
            .child(
                div()
                    .relative()
                    // The same height for any filter, so nothing jumps while typing.
                    .h(dp(room.clamp(ROW_HEIGHT * 3., MAX_LIST_HEIGHT)))
                    .child(
                        uniform_list(
                            "environment",
                            self.shown.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.filter_map(|index| this.render_row(index, cx)).collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.scroll),
                    )
                    .vertical_scrollbar(&self.scroll)
                    .children(self.note().map(|note| {
                        h_flex()
                            .absolute()
                            .inset_0()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(note)
                    })),
            )
            .when(count > 0, |view| {
                let text = format!("共 {count} 个，是进程启动时的环境变量，之后在程序里改的不会显示");
                view.child(caption(text, cx))
            })
    }
}

impl<R: Row> DetailView<R> {
    pub(super) fn show_environment(
        &mut self,
        process: ProcessId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("环境变量 · {}（PID {}）", process.name, process.pid);
        let session = self.session.clone();
        let view = cx.new(|cx| EnvironmentView::new(session, process, window, cx));
        let filter = view.read(cx).filter.focus_handle(cx);
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog.title(title.clone()).w(scaled(WIDTH, cx)).child(view.clone())
        });
        window.focus(&filter, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables() -> Vec<Variable> {
        [("HOME", "/root"), ("JAVA_OPTS", "-Xmx1g\n-Da=b"), ("PATH", "/usr/bin:/bin")]
            .map(|(name, value)| Variable { name: name.into(), value: value.into() })
            .to_vec()
    }

    #[test]
    fn the_filter_looks_at_names_and_values() {
        assert_eq!(select(&variables(), ""), [0, 1, 2]);
        assert_eq!(select(&variables(), "java"), [1]);
        assert_eq!(select(&variables(), "BIN path"), [2]);
        assert_eq!(select(&variables(), "home=/root"), [0]);
        assert!(select(&variables(), "nothing").is_empty());
    }

    #[test]
    fn what_is_copied_is_what_is_shown() {
        assert_eq!(as_text(&variables(), &[0, 2]), "HOME=/root\nPATH=/usr/bin:/bin\n");
        assert_eq!(one_line("-Xmx1g\n-Da=b\t"), "-Xmx1g ⏎ -Da=b ");
    }
}
