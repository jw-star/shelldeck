//! The SFTP pane: folder tree, file list, and the actions on them.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, IntoElement, Pixels, Render, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, actions, KeyBinding,
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::Notification,
        menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        scroll::ScrollableElement as _,
        spinner::Spinner,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*, px, uniform_list,
};

use super::{
    Answer, confirm, format,
    layout::Layout,
    notify_error,
    transfers::{Job, TransferEvent, Transfers},
};
use crate::{
    files::{downloads_dir, temporary_folder},
    folders::FolderStore,
    preview::is_document,
    shortcuts,
    ssh::{
        self, Session,
        sftp::{Entry, EntryKind, FileError, RemoteFiles, RemotePath, file_name, parent},
    },
};

mod columns;
mod follow;
mod pane;
mod sort;
mod visited;

use columns::DragStart;
use follow::Follow;
use sort::{Order, sorted};
use visited::{Chosen, Visited};

const ROW_HEIGHT: f32 = 24.;
/// In a narrow window the columns on the right give way to the name.
const NAME_MIN_WIDTH: Pixels = px(140.);
/// Folders that open faster than this show no animation, which would only flicker.
const SPINNER_DELAY: Duration = Duration::from_millis(150);
const KEY_CONTEXT: &str = "FileList";

actions!(files, [OpenSelected, RenameSelected, DeleteSelected, GoUp, Reload, SelectAllFiles]);

pub fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(shortcuts::FILE_RENAME.keys(), RenameSelected, context),
        KeyBinding::new(shortcuts::FILE_OPEN.keys(), OpenSelected, context),
        KeyBinding::new(shortcuts::FILE_UP.keys(), GoUp, context),
        KeyBinding::new(shortcuts::FILE_DELETE.keys(), DeleteSelected, context),
        KeyBinding::new(shortcuts::FILE_RELOAD.keys(), Reload, context),
        KeyBinding::new(shortcuts::FILE_SELECT_ALL.keys(), SelectAllFiles, context),
    ]);
}

enum State {
    Offline,
    Opening,
    Ready(RemoteFiles),
    Failed(String),
}

struct TreeRow {
    path: RemotePath,
    depth: usize,
    expanded: bool,
}

pub struct FilesView {
    state: State,
    focus_handle: FocusHandle,
    folder: RemotePath,
    entries: Vec<Entry>,
    /// None until a heading is clicked.
    order: Option<Order>,
    selected: HashSet<RemotePath>,
    /// Where a shift-click range starts.
    anchor: Option<usize>,
    /// Sub-folders of every folder we have listed.
    branches: HashMap<RemotePath, Vec<RemotePath>>,
    expanded: HashSet<RemotePath>,
    address: Entity<InputState>,
    transfers: Entity<Transfers>,
    visited: Entity<Visited>,
    layout: Entity<Layout>,
    follow: Follow,
    /// A line between two columns, while the mouse holds it.
    dragging: Option<DragStart>,
    loading: Option<Task<()>>,
    /// The folder `loading` is about to show.
    opening: Option<RemotePath>,
    /// Folders being listed, and whether that has taken long enough to say so.
    busy: HashMap<RemotePath, bool>,
    list_scroll: UniformListScrollHandle,
    tree_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

pub enum FilesEvent {
    /// A command line that enters a folder.
    OpenInTerminal(String),
    Preview { files: RemoteFiles, entry: Entry },
}

impl EventEmitter<FilesEvent> for FilesView {}

impl Focusable for FilesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FilesView {
    pub fn new(
        folders: FolderStore,
        layout: Entity<Layout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("远程路径"));
        let transfers = cx.new(Transfers::new);
        let visited = cx.new(|cx| Visited::new(folders, cx));
        let subscriptions = vec![
            cx.subscribe_in(&address, window, |this, address, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let text = address.read(cx).value().trim().to_owned();
                    this.go_to_typed(text, window, cx);
                }
            }),
            cx.subscribe_in(&transfers, window, Self::on_transfer_event),
            cx.subscribe_in(&visited, window, |this, _, Chosen(folder), window, cx| {
                this.go_to(folder.as_str().into(), window, cx);
            }),
            cx.observe_in(&layout, window, |this, _, window, cx| {
                this.follow_switch(window, cx);
                cx.notify();
            }),
        ];
        Self {
            state: State::Offline,
            focus_handle: cx.focus_handle(),
            folder: RemotePath::default(),
            entries: Vec::new(),
            order: None,
            selected: HashSet::new(),
            anchor: None,
            branches: HashMap::new(),
            expanded: HashSet::new(),
            address,
            transfers,
            visited,
            layout,
            follow: Follow::default(),
            dragging: None,
            loading: None,
            opening: None,
            busy: HashMap::new(),
            list_scroll: UniformListScrollHandle::new(),
            tree_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn attach(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.state = State::Opening;
        self.follow_session(session.clone(), window, cx);
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let opened = ssh::run(async move {
                let files = session.open_files().await.map_err(|error| error.to_string())?;
                let home = files.home().await.map_err(|error| error.to_string())?;
                Ok::<_, String>((files, home))
            });
            let Ok(opened) = opened.await else {
                return;
            };
            // The tab may have been closed meanwhile.
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok((files, home)) => {
                    this.state = State::Ready(files);
                    this.visited.update(cx, |visited, cx| visited.set_offline(false, cx));
                    // After a reconnect, stay where the user was.
                    let last = Some(this.folder.clone()).filter(|folder| !folder.is_empty());
                    let folder = this.follow.early.take().or(last).unwrap_or(home);
                    this.go_to(folder, window, cx);
                }
                Err(error) => {
                    this.state = State::Failed(error);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.state = State::Offline;
        self.follow = Follow::default();
        self.visited.update(cx, |visited, cx| visited.set_offline(true, cx));
        self.loading = None;
        self.opening = None;
        self.busy.clear();
        cx.notify();
    }

    fn mark_busy(&mut self, path: RemotePath, cx: &mut Context<Self>) {
        self.busy.insert(path.clone(), false);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPINNER_DELAY).await;
            // The tab may have been closed.
            let _ = this.update(cx, |this, cx| {
                if let Some(is_slow) = this.busy.get_mut(&path) {
                    *is_slow = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_opening(&mut self, path: RemotePath, cx: &mut Context<Self>) {
        self.finish_opening(cx);
        self.opening = Some(path.clone());
        self.mark_busy(path, cx);
    }

    fn finish_opening(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.opening.take() {
            self.busy.remove(&path);
            cx.notify();
        }
    }

    fn is_slow(&self, path: &RemotePath) -> bool {
        self.busy.get(path).copied().unwrap_or(false)
    }

    fn remote(&self) -> Option<RemoteFiles> {
        match &self.state {
            State::Ready(files) => Some(files.clone()),
            _ => None,
        }
    }

    fn go_to_typed(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.remote() else {
            return;
        };
        // The server expands neither "~" nor "" itself; both mean home.
        let path = match text.strip_prefix('~') {
            Some(rest) => format!(".{rest}"),
            None if text.is_empty() => ".".to_owned(),
            None => text,
        };
        self.start_opening(path.as_str().into(), cx);
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let resolved = ssh::run(async move { files.canonicalize(path.into()).await }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_opening(cx);
                match resolved {
                    Ok(Ok(path)) => this.go_to(path, window, cx),
                    Ok(Err(error)) => notify_error(format!("无法打开目录：{error}"), window, cx),
                    // The connection is gone; the session view says so.
                    Err(_) => {}
                }
            });
        }));
    }

    fn go_to(&mut self, folder: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.remote() else {
            return;
        };
        self.start_opening(folder.clone(), cx);
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let target = folder.clone();
            let listed = ssh::run(async move { files.list(target).await }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_opening(cx);
                match listed {
                    Ok(Ok(entries)) => this.show(folder, entries, window, cx),
                    Ok(Err(error)) => {
                        let name = folder.to_string_lossy().into_owned();
                        notify_error(format!("无法打开 {name}：{error}"), window, cx);
                        this.sync_address(window, cx);
                    }
                    // The connection is gone; the session view says so.
                    Err(_) => {}
                }
            });
        }));
    }

    fn show(
        &mut self,
        folder: RemotePath,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.branches.insert(folder.clone(), sub_folders(&entries));
        self.expanded.extend(std::iter::successors(parent(&folder), parent));
        let names: HashSet<&RemotePath> = entries.iter().map(|entry| &entry.path).collect();
        self.selected.retain(|path| names.contains(path));
        if self.folder != folder {
            self.anchor = None;
            self.list_scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        }
        self.folder = folder;
        self.entries = sorted(entries, self.order);
        // A name that is not text could not be opened again from the list.
        if let Ok(folder) = self.folder.to_str() {
            self.visited.update(cx, |visited, cx| visited.visit(folder, cx));
        }
        // The files are on screen; the tree above them fills in behind.
        let parents: Vec<_> = std::iter::successors(parent(&self.folder), parent).collect();
        for path in parents {
            self.load_branch(path, cx);
        }
        self.scroll_tree_to_folder();
        self.sync_address(window, cx);
        cx.notify();
    }

    fn scroll_tree_to_folder(&self) {
        let row = self.tree_rows().iter().position(|row| row.path == self.folder);
        if let Some(row) = row {
            self.tree_scroll.scroll_to_item(row, gpui_kit::ScrollStrategy::Nearest);
        }
    }

    fn sync_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.folder.to_string_lossy().into_owned();
        self.address.update(cx, |address, cx| address.set_value(text, window, cx));
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to(self.folder.clone(), window, cx);
    }

    fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = parent(&self.folder).filter(|parent| *parent != self.folder) {
            self.go_to(parent, window, cx);
        }
    }

    fn toggle_branch(&mut self, path: RemotePath, cx: &mut Context<Self>) {
        if self.expanded.remove(&path) {
            cx.notify();
            return;
        }
        self.expanded.insert(path.clone());
        cx.notify();
        self.load_branch(path, cx);
    }

    /// Lists the sub-folders of `path` for the tree, unless that is known or underway.
    fn load_branch(&mut self, path: RemotePath, cx: &mut Context<Self>) {
        let is_known = self.branches.contains_key(&path) || self.busy.contains_key(&path);
        let Some(files) = self.remote().filter(|_| !is_known) else {
            return;
        };
        self.mark_busy(path.clone(), cx);
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let listed = ssh::run(async move { files.list(target).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&path);
                // Without an answer the connection is gone, and nothing is known.
                if let Ok(listed) = listed {
                    // An unreadable folder shows as empty; opening it explains why.
                    let folders = listed.map(|entries| sub_folders(&entries)).unwrap_or_default();
                    let is_above = std::iter::successors(parent(&this.folder), parent)
                        .any(|above| above == path);
                    this.branches.insert(path, folders);
                    if is_above {
                        this.scroll_tree_to_folder();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tree_rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        let mut pending = vec![(RemotePath::from("/"), 0)];
        while let Some((path, depth)) = pending.pop() {
            let expanded = self.expanded.contains(&path);
            if expanded && let Some(children) = self.branches.get(&path) {
                pending.extend(children.iter().rev().map(|child| (child.clone(), depth + 1)));
            }
            rows.push(TreeRow { path, depth, expanded });
        }
        rows
    }

    fn selection(&self) -> Vec<Entry> {
        self.entries.iter().filter(|entry| self.selected.contains(&entry.path)).cloned().collect()
    }

    fn on_row_click(&mut self, index: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let Some(entry) = self.entries.get(index).cloned() else {
            return;
        };
        if event.click_count() == 2 {
            self.open(&entry, window, cx);
            return;
        }
        let modifiers = event.modifiers();
        if modifiers.shift
            && let Some(anchor) = self.anchor.filter(|anchor| *anchor < self.entries.len())
        {
            let range = anchor.min(index)..=anchor.max(index);
            self.selected = self.entries[range].iter().map(|entry| entry.path.clone()).collect();
        } else if modifiers.secondary(cx) {
            if !self.selected.remove(&entry.path) {
                self.selected.insert(entry.path);
            }
            self.anchor = Some(index);
        } else {
            self.selected = HashSet::from([entry.path]);
            self.anchor = Some(index);
        }
        cx.notify();
    }

    /// Opens a folder; a file is shown here, or by another program if that suits it better.
    fn open(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        if entry.is_directory() {
            self.go_to(entry.path.clone(), window, cx);
        } else if is_document(&entry.name.to_string_lossy()) {
            self.ask_open_outside(entry.clone(), window, cx);
        } else if let Some(files) = self.remote() {
            cx.emit(FilesEvent::Preview { files, entry: entry.clone() });
        }
    }

    fn ask_open_outside(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("用系统程序打开“{}”？", entry.name.to_string_lossy());
        let size = match entry.kind {
            // The size of a link says nothing about the file.
            EntryKind::Link { .. } => String::new(),
            _ => format!("（{}）", format::bytes(entry.size)),
        };
        let detail = format!("会先下载到临时文件夹{size}，在里面修改不会传回服务器。");
        let view = cx.weak_entity();
        confirm(title, detail, Answer::Go("打开"), window, cx, move |window, cx| {
            let source = entry.path.clone();
            let _ = view.update(cx, |this, cx| match temporary_folder() {
                Ok(folder) => this.start(Job::Open { source, folder }, cx),
                Err(error) => notify_error(format!("无法建立临时文件夹：{error}"), window, cx),
            });
        });
    }

    /// Opens a copy in the text editor. What is changed there stays there.
    fn open_in_editor(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        match temporary_folder() {
            Ok(folder) => {
                self.start(Job::Edit { source: entry.path.clone(), folder }, cx);
                let note = "会在系统编辑器里打开一份副本，在里面修改不会传回服务器";
                window.push_notification(Notification::info(note), cx);
            }
            Err(error) => notify_error(format!("无法建立临时文件夹：{error}"), window, cx),
        }
    }

    pub fn download_here(&mut self, entry: Entry, cx: &mut Context<Self>) {
        self.download(vec![entry], downloads_dir(), cx);
    }

    fn start(&mut self, job: Job, cx: &mut Context<Self>) {
        if let Some(files) = self.remote() {
            self.transfers.update(cx, |transfers, cx| transfers.start(job, files, cx));
        }
    }

    fn download(&mut self, entries: Vec<Entry>, folder: PathBuf, cx: &mut Context<Self>) {
        for entry in entries {
            self.start(Job::Download { source: entry.path, folder: folder.clone() }, cx);
        }
    }

    fn download_to(&mut self, entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("下载到")
            .set_directory(downloads_dir())
            .pick_folder();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(folder) = dialog.await {
                let _ = this.update(cx, |this, cx| {
                    this.download(entries, folder.path().to_owned(), cx);
                });
            }
        })
        .detach();
    }

    fn upload(&mut self, sources: Vec<PathBuf>, folder: RemotePath, cx: &mut Context<Self>) {
        for source in sources {
            self.start(Job::Upload { source, folder: folder.clone() }, cx);
        }
    }

    fn pick_uploads(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.folder.clone();
        let dialog = rfd::AsyncFileDialog::new().set_title("选择要上传的内容");
        cx.spawn_in(window, async move |this, cx| {
            let picked =
                if folders { dialog.pick_folders().await } else { dialog.pick_files().await };
            let sources: Vec<PathBuf> =
                picked.unwrap_or_default().iter().map(|file| file.path().to_owned()).collect();
            let _ = this.update(cx, |this, cx| this.upload(sources, target, cx));
        })
        .detach();
    }

    fn on_transfer_event(
        &mut self,
        _: &Entity<Transfers>,
        event: &TransferEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TransferEvent::Uploaded(folder) if *folder == self.folder => self.reload(window, cx),
            TransferEvent::Uploaded(_) => {}
        }
    }

    /// Runs a change on the server, then shows its result or its error.
    fn change<F>(
        &mut self,
        failure: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(RemoteFiles) -> F,
    ) where
        F: Future<Output = Result<(), FileError>> + Send + 'static,
    {
        let Some(files) = self.remote() else {
            return;
        };
        let changed = ssh::run(work(files));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(changed) = changed.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = changed {
                    notify_error(format!("{failure}：{error}"), window, cx);
                }
                // Even a failure may have changed something, such as a partly
                // deleted folder.
                this.branches.clear();
                this.reload(window, cx);
            });
        })
        .detach();
    }

    fn ask_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        let view = cx.weak_entity();
        ask_name("新建文件夹", "", window, cx, move |name, window, cx| {
            let path = folder.join(name);
            let _ = view.update(cx, |this, cx| {
                this.change("无法新建文件夹", window, cx, |files| async move {
                    files.create_folder(path).await
                });
            });
        });
    }

    fn ask_rename(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let old = entry.name.to_string_lossy().into_owned();
        let folder = self.folder.clone();
        let view = cx.weak_entity();
        ask_name("重命名", &old.clone(), window, cx, move |name, window, cx| {
            if name == old {
                return;
            }
            let (from, to) = (entry.path.clone(), folder.join(name));
            let _ = view.update(cx, |this, cx| {
                this.change("无法重命名", window, cx, |files| async move {
                    files.rename(from, to).await
                });
            });
        });
    }

    fn ask_delete(&mut self, entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = entries.first() else {
            return;
        };
        let title = if entries.len() == 1 {
            format!("删除“{}”？", first.name.to_string_lossy())
        } else {
            format!("删除所选的 {} 项？", entries.len())
        };
        let view = cx.weak_entity();
        confirm(
            title,
            "将从服务器上永久删除，文件夹会连同其中的内容一起删除，无法恢复。".to_owned(),
            Answer::Destroy("删除"),
            window,
            cx,
            move |window, cx| {
                let entries = entries.clone();
                let _ = view.update(cx, |this, cx| {
                    this.change("删除失败", window, cx, |files| async move {
                        for entry in entries {
                            files.remove(entry.path).await?;
                        }
                        Ok(())
                    });
                });
            },
        );
    }
}

/// `None` for names that a shell prompt cannot take as typed text.
fn cd_command(folder: &RemotePath) -> Option<String> {
    let path = folder.to_str().ok().filter(|path| !path.contains(char::is_control))?;
    // The path is absolute, so it cannot be mistaken for an option.
    Some(format!("cd '{}'", path.replace('\'', r"'\''")))
}

fn sub_folders(entries: &[Entry]) -> Vec<RemotePath> {
    entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Directory)
        .map(|entry| entry.path.clone())
        .collect()
}

fn ask_name(
    title: &'static str,
    initial: &str,
    window: &mut Window,
    cx: &mut App,
    on_answer: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let initial = initial.to_owned();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    let on_answer = std::rc::Rc::new(on_answer);
    let first_build = Cell::new(true);
    window.open_alert_dialog(cx, move |dialog, window, cx| {
        if first_build.replace(false) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        let (answer, field) = (on_answer.clone(), input.clone());
        dialog
            .title(title)
            .child(Input::new(&input))
            .button_props(
                DialogButtonProps::default().ok_text("确定").cancel_text("取消").show_cancel(true),
            )
            .on_ok(move |_, window, cx| {
                let name = field.read(cx).value().trim().to_owned();
                if name.is_empty() || name.contains('/') || name == "." || name == ".." {
                    notify_error("名称不能为空，也不能包含“/”", window, cx);
                    return false;
                }
                answer(name, window, cx);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_cannot_run_commands_in_the_terminal() {
        let command = |path: &str| cd_command(&RemotePath::from(path));
        assert_eq!(command("/a b/$(id)").as_deref(), Some("cd '/a b/$(id)'"));
        assert_eq!(command("/it's; id").as_deref(), Some(r"cd '/it'\''s; id'"));
        assert_eq!(command("/a\rid"), None);
        assert_eq!(command("/a\u{1b}[A"), None);
    }
}
