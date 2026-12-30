//! A window for a remote file, for reading and editing: as text with colors.
//! It stays in memory and never reaches this computer's disk.

use gpui_kit::{
    AnyElement, AnyWindowHandle, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyBinding, Render, SharedString, Subscription, Task, Window, actions,
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Editor, EditorState, InputEvent, TabSize},
        notification::Notification,
        v_flex,
    },
    div, prelude::*,
};

use super::{
    Answer, caption, confirm, confirm_discard, dp, refresh_hover,
    files::FilesView,
    format, notify_error, settings_window,
    workspace::{CloseTab, FindInTerminal, OpenSettings},
};
use crate::{
    assets,
    preview::{self, EDIT_LIMIT, Extent, Format, Part, Preview, TEXT_LIMIT, Text, indentation, language},
    shortcuts,
    ssh::{
        self,
        sftp::{Entry, FileError, RemotePath, file_name},
    },
};

mod status;

use status::Details;

actions!(preview, [SavePreview]);

const CONTEXT: &str = "Preview";

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(shortcuts::SAVE.keys(), SavePreview, Some(CONTEXT))]);
}

pub enum PreviewEvent {
    /// Its window is gone.
    Closed,
    Saved,
}

enum State {
    Reading,
    Text(Entity<EditorState>),
    /// Why there is nothing to see.
    Nothing(String),
}

/// A text that can be written back.
struct Document {
    format: Format,
    /// The text as it is on the server.
    saved: String,
    /// The file as it was then. None if a save failed halfway: whatever is
    /// there now is worth less than the text here.
    bytes: Option<Vec<u8>>,
}

pub struct PreviewView {
    /// Has the connection, which may be a new one by the time of saving.
    files: Entity<FilesView>,
    /// Tells apart files of the same name.
    server: SharedString,
    /// None until it is open.
    window: Option<AnyWindowHandle>,
    entry: Entry,
    state: State,
    part: Part,
    /// Stays with the file once all of it was asked for.
    extent: Extent,
    /// Set while the rest of a long file is on its way.
    is_loading_all: bool,
    /// None for what can only be read.
    document: Option<Document>,
    is_changed: bool,
    _editing: Option<[Subscription; 2]>,
    saving: Option<Task<()>>,
    size: u64,
    /// Size and the like, behind the name.
    facts: String,
    details: Option<Details>,
    /// Line and column, from 1.
    cursor: (u32, u32),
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
    /// Reads nothing before [`Self::start`].
    pub fn new(files: Entity<FilesView>, server: SharedString, entry: Entry, cx: &mut Context<Self>) -> Self {
        Self {
            files,
            server,
            window: None,
            entry,
            state: State::Reading,
            part: Part::All,
            extent: Extent::Glance,
            is_loading_all: false,
            document: None,
            is_changed: false,
            _editing: None,
            saving: None,
            size: 0,
            facts: String::new(),
            details: None,
            cursor: (1, 1),
            focus_handle: cx.focus_handle(),
            reading: Task::ready(()),
        }
    }

    /// Call when its window opens.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = Some(window.window_handle());
        window.set_window_title(&format!("{} — {}", self.name(), self.server));
        window.focus(&self.focus_handle, cx);
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            // Without the view there is nothing to lose.
            view.update(cx, |this, cx| this.ask_close(window, cx)).is_err()
        });
        self.read(window, cx);
    }

    pub fn path(&self) -> &RemotePath {
        &self.entry.path
    }

    pub fn window_handle(&self) -> Option<AnyWindowHandle> {
        self.window
    }

    fn ask_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // It has asked already.
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(name) = self.unsaved() else {
            return self.close(window, cx);
        };
        let view = cx.weak_entity();
        confirm_discard(&[name], window, cx, move |window, cx| {
            // The tab may be closed already, and this window with it.
            let _ = view.update(cx, |this, cx| this.close(window, cx));
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PreviewEvent::Closed);
        window.remove_window();
    }

    /// The progress is in the other window.
    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.read(cx).remote().is_none() {
            return notify_error(OFFLINE, window, cx);
        }
        let entries = vec![self.entry.clone()];
        if self.files.update(cx, |files, cx| files.download_here(entries, window, cx)) {
            window.push_notification(Notification::info("开始下载，进度在主窗口的传输记录里"), cx);
        }
    }

    /// The name of the file if something would be lost by closing it.
    pub fn unsaved(&self) -> Option<String> {
        self.is_changed.then(|| self.name())
    }

    fn name(&self) -> String {
        self.entry.name.to_string_lossy().into_owned()
    }

    fn ask_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.unsaved() else {
            return self.read(window, cx);
        };
        let view = cx.weak_entity();
        confirm_discard(&[name], window, cx, move |window, cx| {
            // The preview may be closed already.
            let _ = view.update(cx, |this, cx| this.read(window, cx));
        });
    }

    /// Whether the rest of a file that is shown in part may be loaded.
    fn can_load_all(&self) -> bool {
        self.part != Part::All && self.size <= EDIT_LIMIT
    }

    fn load_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extent = Extent::Whole;
        self.read(window, cx);
    }

    /// Reads the file, again if it is on screen already.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.files.read(cx).remote() else {
            return self.read_nothing(window, cx);
        };
        let loaded = ssh::run(preview::load(files, self.entry.path.clone(), self.extent));
        self.is_loading_all = self.extent == Extent::Whole && self.part != Part::All;
        cx.notify();
        self.reading = cx.spawn_in(window, async move |this, cx| {
            let loaded = loaded.await;
            // The preview may be closed already.
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_loading_all = false;
                cx.notify();
                match loaded {
                    Ok(loaded) => this.show(loaded, window, cx),
                    // Without an answer the connection is gone.
                    Err(_) => this.read_nothing(window, cx),
                }
            });
        });
    }

    /// What is on screen already stays.
    fn read_nothing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.state {
            State::Text(_) => notify_error(OFFLINE, window, cx),
            State::Reading | State::Nothing(_) => self.state = State::Nothing(OFFLINE.into()),
        }
        cx.notify();
    }

    fn show(&mut self, loaded: Result<Preview, FileError>, window: &mut Window, cx: &mut Context<Self>) {
        self.facts.clear();
        self.document = None;
        self.is_changed = false;
        self.state = match loaded {
            Err(FileError::NotText) => State::Nothing("这种文件无法预览，可以下载后查看".into()),
            Err(error) => State::Nothing(format!("无法读取：{error}")),
            Ok(Preview { size, text, part, bytes }) => {
                self.facts = facts(size, &text, part);
                self.details = Some(Details::new(&self.entry.path, &text));
                self.size = size;
                self.document = text.format.map(|format| Document {
                    format,
                    saved: text.text.clone(),
                    bytes: Some(bytes),
                });
                // The end stays in view when the rest is added before it.
                let shows_end = part == Part::End || self.part == Part::End;
                self.part = part;
                let editor = self.editor(text, shows_end, window, cx);
                self._editing = Some([
                    cx.subscribe(&editor, |this, _, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            this.compare(cx);
                        }
                    }),
                    cx.observe(&editor, |this, editor, cx| this.follow_cursor(&editor, cx)),
                ]);
                self.follow_cursor(&editor, cx);
                State::Text(editor)
            }
        };
        cx.notify();
    }

    fn editor(&self, text: Text, shows_end: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<EditorState> {
        let language = language(&file_name(&self.entry.path).to_string_lossy(), &text.text);
        // Recipes in a makefile need tabs, even in an empty one.
        let (tab_size, hard_tabs) =
            indentation(&text.text).unwrap_or((2, language.starts_with("make") || language == "mk"));
        let previous = match &self.state {
            State::Text(editor) => Some(editor.read(cx).scroll_offset()),
            _ => None,
        };
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .folding(false)
                .tab_size(TabSize { tab_size, hard_tabs })
                .default_value(text.text)
        });
        editor.update(cx, |editor, cx| {
            if shows_end {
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

    fn follow_cursor(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let position = editor.read(cx).cursor_position();
        let cursor = (position.line + 1, position.character + 1);
        // The editor also reports every blink.
        if cursor != self.cursor {
            self.cursor = cursor;
            cx.notify();
        }
    }

    /// Undoing everything counts as unchanged.
    fn compare(&mut self, cx: &mut Context<Self>) {
        let (State::Text(editor), Some(document)) = (&self.state, &self.document) else {
            return;
        };
        let text = editor.read(cx).text();
        let is_changed = *text != document.saved.as_str();
        if is_changed != self.is_changed {
            self.is_changed = is_changed;
            cx.notify();
        }
    }

    /// Unless it `overwrites`, a file that changed on the server is left alone.
    fn save(&mut self, overwrites: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (State::Text(editor), Some(document)) = (&self.state, &self.document) else {
            return;
        };
        if self.saving.is_some() || !self.is_changed {
            return;
        }
        let Some(files) = self.files.read(cx).remote() else {
            return notify_error(OFFLINE, window, cx);
        };
        let text = editor.read(cx).text().to_string();
        let bytes = document.format.encode(&text);
        let expected = document.bytes.clone().filter(|_| !overwrites);
        let (path, written) = (self.entry.path.clone(), bytes.clone());
        // A task of its own: closing the preview must not stop it halfway.
        let saved = ssh::run(async move {
            tokio::spawn(async move { files.replace(path, expected, written).await }).await
        });
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            // The preview may be closed already.
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = None;
                match saved {
                    Ok(Ok(result)) => this.finish_save(result, text, bytes, window, cx),
                    _ => notify_error("没能保存，请再试一次", window, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn finish_save(
        &mut self,
        result: Result<(), FileError>,
        text: String,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &mut self.document else {
            return;
        };
        match result {
            Ok(()) => {
                let decoded = Text::decode(&bytes, Part::All);
                self.facts = facts(bytes.len() as u64, &decoded, Part::All);
                self.details = Some(Details::new(&self.entry.path, &decoded));
                (document.saved, document.bytes) = (text, Some(bytes));
                // There may have been typing meanwhile.
                self.compare(cx);
                cx.emit(PreviewEvent::Saved);
            }
            Err(FileError::Changed) => self.ask_overwrite(window, cx),
            Err(error) => {
                if matches!(error, FileError::Unfinished(_)) {
                    document.bytes = None;
                }
                notify_error(format!("没能保存：{error}。修改还在这里，可以再保存一次"), window, cx);
            }
        }
    }

    fn ask_overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("“{}”在服务器上变了", self.name());
        let detail = "打开之后，它在服务器上被修改或删除过。覆盖会丢掉那边的改动。";
        let view = cx.weak_entity();
        confirm(title, detail.into(), Answer::Destroy("覆盖"), window, cx, move |window, cx| {
            // The preview may be closed already.
            let _ = view.update(cx, |this, cx| this.save(true, window, cx));
        });
    }

    fn render_title(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        // Linux only, where its button would close the window without asking.
        let close = cx.listener(|this, _, window, cx| {
            refresh_hover(window);
            this.ask_close(window, cx);
        });
        TitleBar::new().on_close_window(close).child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .px_3()
                .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(self.name()))
                .child(caption(self.server.clone(), cx).min_w_0().truncate())
                .when(self.is_changed, |title| {
                    let note = if self.saving.is_some() { "正在保存…" } else { "● 未保存" };
                    title.child(caption(note, cx).flex_none().text_color(cx.theme().warning))
                }),
        )
    }

    fn render_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let editor = match &self.state {
            State::Text(editor) => Some(editor.clone()),
            _ => None,
        };
        let button = |id: &'static str, icon: Icon, tip: &'static str| {
            Button::new(id).ghost().small().icon(icon).tooltip(tip)
        };
        h_flex()
            .flex_none()
            .h(dp(36.))
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .child(caption(self.facts.clone(), cx).min_w_0().truncate()),
            )
            .when(self.can_load_all(), |bar| {
                bar.child(
                    Button::new("load-all")
                        .small()
                        .label(if self.is_loading_all { "正在加载…" } else { "加载全部并编辑" })
                        .disabled(self.is_loading_all)
                        .on_click(cx.listener(|this, _, window, cx| this.load_all(window, cx))),
                )
            })
            .when(self.document.is_some(), |bar| {
                bar.child(
                    Button::new("save-preview")
                        .small()
                        .label("保存")
                        .map(|save| if self.is_changed { save.primary() } else { save.ghost() })
                        .disabled(!self.is_changed || self.saving.is_some())
                        .tooltip(shortcuts::SAVE.tip("保存到服务器"))
                        .on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx))),
                )
            })
            .children(editor.map(|editor| {
                let act = |act: fn(&mut EditorState, &mut Context<EditorState>)| {
                    let editor = editor.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| editor.update(cx, act)
                };
                h_flex()
                    .gap_1()
                    .child(
                        button("preview-start", Icon::empty().path(assets::SCROLL_START), "滚到开头")
                            .on_click(act(|editor, cx| editor.set_selected_range(0..0, cx))),
                    )
                    .child(button("preview-end", Icon::empty().path(assets::SCROLL_END), "滚到底部").on_click(act(
                        |editor, cx| {
                            let end = editor.text().len();
                            editor.set_selected_range(end..end, cx);
                        },
                    )))
                    .child(
                        button("search-preview", IconName::Search.into(), "查找")
                            .on_click(act(|editor, cx| editor.open_search(false, cx))),
                    )
                    .when(self.document.is_some(), |buttons| {
                        buttons.child(
                            button("replace-preview", IconName::Replace.into(), "查找和替换")
                                .on_click(act(|editor, cx| editor.open_search(true, cx))),
                        )
                    })
            }))
            .child(
                button("reload-preview", IconName::RefreshCw.into(), "重新读取")
                    .on_click(cx.listener(|this, _, window, cx| this.ask_reload(window, cx))),
            )
            .child(
                button("download-preview", Icon::empty().path(assets::DOWNLOAD), "下载")
                    .on_click(cx.listener(|this, _, window, cx| this.download(window, cx))),
            )
    }

    fn render_body(&self, cx: &Context<Self>) -> AnyElement {
        match &self.state {
            State::Reading => note("正在读取…", cx),
            State::Nothing(reason) => note(reason, cx),
            State::Text(editor) => {
                Editor::new(editor).readonly(self.document.is_none()).appearance(false).bordered(false).h_full().into_any_element()
            }
        }
    }
}

const OFFLINE: &str = "连接已断开，重新连接后再试";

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
    let mode = match text.format {
        Some(_) => "",
        None if size > EDIT_LIMIT => &format!(" · 超过 {}，只读", format::bytes(EDIT_LIMIT)),
        None if !part.is_empty() => " · 只读",
        None => " · 只读，因为保存会改动其他内容",
    };
    format!("{}{part}{damage}{mode}", format::bytes(size))
}

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // The shortcut means the tab elsewhere.
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.ask_close(window, cx)))
            .on_action(cx.listener(|_, _: &OpenSettings, window, cx| settings_window::open(window, cx)))
            .on_action(cx.listener(|this, _: &SavePreview, window, cx| this.save(false, window, cx)))
            // The shortcut means the terminal elsewhere.
            .on_action(cx.listener(|this, _: &FindInTerminal, _, cx| {
                if let State::Text(editor) = &this.state {
                    editor.update(cx, |editor, cx| editor.open_search(false, cx));
                }
            }))
            .child(self.render_title(cx))
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(self.render_body(cx)))
            .children(self.render_status(cx))
    }
}
