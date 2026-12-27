//! Shows a remote file in the terminal's place: as text with colors.
//! Reads into memory only; the file never reaches the disk.

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Render, Task, Window,
    component::{
        ActiveTheme as _, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Editor, EditorState, Escape},
        v_flex,
    },
    div, prelude::*, px,
};

use super::{caption, format, workspace::FindInTerminal};
use crate::{
    preview::{self, Part, Preview, TEXT_LIMIT, Text, language},
    ssh::{
        self,
        sftp::{Entry, FileError, RemoteFiles, file_name},
    },
};

pub enum PreviewEvent {
    Closed,
    Download(Entry),
}

enum State {
    Reading,
    Text(Entity<EditorState>),
    /// Why there is nothing to see.
    Nothing(String),
}

pub struct PreviewView {
    files: RemoteFiles,
    entry: Entry,
    state: State,
    /// Size and the like, behind the name.
    facts: String,
    focus_handle: FocusHandle,
    reading: Task<()>,
}

impl EventEmitter<PreviewEvent> for PreviewView {}

impl Focusable for PreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PreviewView {
    pub fn new(files: RemoteFiles, entry: Entry, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            files,
            entry,
            state: State::Reading,
            facts: String::new(),
            focus_handle: cx.focus_handle(),
            reading: Task::ready(()),
        };
        this.read(window, cx);
        this
    }

    /// Reads the file, again if it is on screen already.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = ssh::run(preview::load(self.files.clone(), self.entry.path.clone()));
        self.reading = cx.spawn_in(window, async move |this, cx| {
            // Without an answer the connection is gone; the session view says so.
            if let Ok(loaded) = loaded.await {
                // The preview may be closed already.
                let _ = this.update_in(cx, |this, window, cx| this.show(loaded, window, cx));
            }
        });
    }

    fn show(&mut self, loaded: Result<Preview, FileError>, window: &mut Window, cx: &mut Context<Self>) {
        self.facts.clear();
        self.state = match loaded {
            Err(FileError::NotText) => State::Nothing("这种文件无法预览，可以下载后查看".into()),
            Err(error) => State::Nothing(format!("无法读取：{error}")),
            Ok(Preview { size, text, part }) => {
                self.facts = facts(size, &text, part);
                State::Text(self.editor(text, part, window, cx))
            }
        };
        cx.notify();
    }

    fn editor(&self, text: Text, part: Part, window: &mut Window, cx: &mut Context<Self>) -> Entity<EditorState> {
        let language = language(&file_name(&self.entry.path).to_string_lossy(), &text.text);
        let previous = match &self.state {
            State::Text(editor) => Some(editor.read(cx).scroll_offset()),
            _ => None,
        };
        let editor = cx.new(|cx| {
            EditorState::new(window, cx).language(language).folding(false).default_value(text.text)
        });
        editor.update(cx, |editor, cx| {
            if part == Part::End {
                let end = editor.text().len();
                editor.set_selected_range(end..end, cx);
            } else if let Some(offset) = previous {
                editor.set_scroll_offset(offset, cx);
            }
            // So that search and copy work at once, unless the user went elsewhere.
            if self.focus_handle.contains_focused(window, cx) {
                editor.focus(window, cx);
            }
        });
        editor
    }

    fn render_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let editor = match &self.state {
            State::Text(editor) => Some(editor.clone()),
            _ => None,
        };
        let button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id).ghost().small().icon(icon).tooltip(tip)
        };
        h_flex()
            .flex_none()
            .h(px(36.))
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.entry.name.to_string_lossy().into_owned()),
                    )
                    .child(caption(self.facts.clone(), cx).flex_none()),
            )
            .children(editor.map(|editor| {
                button("search-preview", IconName::Search, "查找")
                    .on_click(move |_, _, cx| editor.update(cx, |editor, cx| editor.open_search(false, cx)))
            }))
            .child(
                button("reload-preview", IconName::RefreshCw, "重新读取")
                    .on_click(cx.listener(|this, _, window, cx| this.read(window, cx))),
            )
            .child(
                button("download-preview", IconName::ArrowDown, "下载")
                    .on_click(cx.listener(|this, _, _, cx| cx.emit(PreviewEvent::Download(this.entry.clone())))),
            )
            .child(
                button("close-preview", IconName::Close, "回到终端（Esc）")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Closed))),
            )
    }

    fn render_body(&self, cx: &Context<Self>) -> AnyElement {
        match &self.state {
            State::Reading => note("正在读取…", cx),
            State::Nothing(reason) => note(reason, cx),
            State::Text(editor) => {
                Editor::new(editor).readonly(true).appearance(false).bordered(false).h_full().into_any_element()
            }
        }
    }
}

fn note(text: &str, cx: &App) -> AnyElement {
    div()
        .size_full()
        .p_4()
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.to_owned())
        .into_any_element()
}

fn facts(size: u64, text: &Text, part: Part) -> String {
    let limit = format::bytes(TEXT_LIMIT);
    let part = match part {
        Part::All => String::new(),
        Part::Start => format!(" · 只显示开头 {limit}"),
        Part::End => format!(" · 只显示末尾 {limit}，行号从这里算起"),
    };
    let damage = if text.is_damaged { " · 部分内容无法识别" } else { "" };
    format!("{} · {}{part}{damage}", format::bytes(size), text.encoding)
}

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .bg(cx.theme().background)
            // The editor passes this on when it has nothing to close itself.
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(PreviewEvent::Closed)))
            // The shortcut means the terminal elsewhere.
            .on_action(cx.listener(|this, _: &FindInTerminal, _, cx| {
                if let State::Text(editor) = &this.state {
                    editor.update(cx, |editor, cx| editor.open_search(false, cx));
                }
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PreviewEvent::Closed);
                }
            }))
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(self.render_body(cx)))
    }
}
