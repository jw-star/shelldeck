//! Changes on the server: new folders, names, permissions, and deleting.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::dialog::DialogButtonProps;

use super::*;

#[derive(Clone, Copy)]
pub(super) enum New {
    Folder,
    File,
}

impl FilesView {
    /// Runs a change on the server, then shows its result or its error.
    /// `adapt` follows it up in what is on screen.
    pub(super) fn change<F>(
        &mut self,
        failure: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(RemoteFiles) -> F,
        adapt: impl FnOnce(&mut Self) + 'static,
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
                match changed {
                    Ok(()) => adapt(this),
                    Err(error) => notify_error(format!("{failure}：{error}"), window, cx),
                }
                // Even a failure may have changed something, such as a partly
                // deleted folder.
                this.refresh_tree(cx);
                this.reload(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn ask_new(&mut self, new: New, folder: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        let (title, failure) = match new {
            New::Folder => ("新建文件夹", "无法新建文件夹"),
            New::File => ("新建文件", "无法新建文件"),
        };
        let view = cx.weak_entity();
        ask_name(title, "", window, cx, move |name, window, cx| {
            let (path, folder) = (folder.join(name), folder.clone());
            let _ = view.update(cx, |this, cx| {
                this.change(
                    failure,
                    window,
                    cx,
                    move |files| async move {
                        match new {
                            New::Folder => files.create_folder(path).await,
                            New::File => files.create_file(path).await,
                        }
                    },
                    // Where the new one can be seen. The tree has no files.
                    move |this| {
                        if matches!(new, New::Folder) {
                            this.expanded.insert(folder);
                        }
                    },
                );
            });
        });
    }

    pub(super) fn ask_rename(&mut self, path: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = parent(&path) else {
            return;
        };
        let old = file_name(&path).to_string_lossy().into_owned();
        let view = cx.weak_entity();
        ask_name("重命名", &old.clone(), window, cx, move |name, window, cx| {
            if name == old {
                return;
            }
            let (from, to) = (path.clone(), folder.join(name));
            let (old, new) = (from.clone(), to.clone());
            let _ = view.update(cx, |this, cx| {
                this.change(
                    "无法重命名",
                    window,
                    cx,
                    |files| async move { files.rename(from, to).await },
                    move |this| {
                        this.folder = moved(&this.folder, &old, &new);
                        this.expanded = this.expanded.iter().map(|path| moved(path, &old, &new)).collect();
                    },
                );
            });
        });
    }

    pub(super) fn ask_delete(&mut self, paths: Vec<RemotePath>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = paths.first() else {
            return;
        };
        let title = if paths.len() == 1 {
            format!("删除“{}”？", file_name(first).to_string_lossy())
        } else {
            format!("删除所选的 {} 项？", paths.len())
        };
        let place = parent(first).unwrap_or_default().to_string_lossy().into_owned();
        let detail = format!("位置：{place}\n将从服务器上永久删除，文件夹会连同其中的内容一起删除，无法恢复。");
        let view = cx.weak_entity();
        confirm(title, detail, Answer::Destroy("删除"), window, cx, move |window, cx| {
            let (paths, deleted) = (paths.clone(), paths.clone());
            let _ = view.update(cx, |this, cx| {
                this.change(
                    "删除失败",
                    window,
                    cx,
                    |files| async move { files.remove(paths).await },
                    move |this| {
                        let is_gone = |path: &RemotePath| deleted.iter().any(|gone| is_within(path, gone));
                        this.expanded.retain(|path| !is_gone(path));
                        if let Some(left) = std::iter::successors(Some(this.folder.clone()), parent)
                            .find(|path| !is_gone(path))
                        {
                            this.folder = left;
                        }
                    },
                );
            });
        });
    }
}

/// Whether `path` is `folder` or somewhere in it.
fn is_within(path: &RemotePath, folder: &RemotePath) -> bool {
    path.strip_prefix(&folder[..]).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

/// Where `path` is after `from` was renamed to `to`.
fn moved(path: &RemotePath, from: &RemotePath, to: &RemotePath) -> RemotePath {
    if !is_within(path, from) {
        return path.clone();
    }
    RemotePath::from([&to[..], &path[from.len()..]].concat())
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
    let on_answer = Rc::new(on_answer);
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
    fn what_is_open_moves_along_with_a_renamed_folder() {
        let moved = |path: &str| moved(&path.into(), &"/a/b".into(), &"/a/new".into()).to_string();
        assert_eq!(moved("/a/b"), "/a/new");
        assert_eq!(moved("/a/b/c d/e"), "/a/new/c d/e");
        assert_eq!(moved("/a/bc"), "/a/bc");
        assert_eq!(moved("/a"), "/a");
    }
}
