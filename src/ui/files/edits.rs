//! Copies of remote files that are open in another program. What is saved there
//! goes back to the server.

use std::{cell::RefCell, path::Path, time::SystemTime};

use futures::channel::oneshot;
use gpui_kit::AsyncWindowContext;

use super::*;
use crate::{files::open_in_editor, ssh::sftp::RESTORE_LIMIT};

const CHECK_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Edit {
    id: usize,
    name: String,
    /// Something was saved in the copy and is not on the server.
    is_unsent: bool,
    /// Dropping the task ends the watching.
    _watch: Option<Task<()>>,
}

/// Changes whenever a file is written.
type Stamp = (SystemTime, u64);

fn stamp(copy: &Path) -> Option<Stamp> {
    // Some programs replace the file, so it can be gone for a moment.
    let metadata = std::fs::metadata(copy).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

struct Watch {
    id: usize,
    name: String,
    source: RemotePath,
    copy: PathBuf,
    /// What the server has, unless a save there failed halfway.
    sent: Option<Vec<u8>>,
}

enum Sent {
    Yes,
    /// Not until the copy is saved again.
    No,
    /// As soon as there is a connection.
    Later,
}

impl FilesView {
    pub(super) fn open_in_editor(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        match temporary_folder() {
            Ok(folder) => self.start(Job::Edit { source: entry.path.clone(), folder }, cx),
            Err(error) => notify_error(format!("无法建立临时文件夹：{error}"), window, cx),
        }
    }

    /// The name of a file that would lose changes if the tab was closed.
    pub fn unsent(&self) -> Option<String> {
        self.edits.iter().find(|edit| edit.is_unsent).map(|edit| edit.name.clone())
    }

    /// Opens a downloaded copy and sends back what is saved in it.
    pub(super) fn start_edit(
        &mut self,
        source: RemotePath,
        copy: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = file_name(&source).to_string_lossy().into_owned();
        let is_small = std::fs::metadata(&copy).is_ok_and(|metadata| metadata.len() <= RESTORE_LIMIT);
        // Before the editor can change anything.
        let sent = is_small.then(|| std::fs::read(&copy)).transpose();
        let sent = match sent.and_then(|sent| open_in_editor(&copy).map(|()| sent)) {
            Ok(sent) => sent,
            Err(error) => return notify_error(format!("无法打开“{name}”：{error}"), window, cx),
        };
        if sent.is_none() {
            let limit = format::bytes(RESTORE_LIMIT);
            let note = format!("“{name}”超过 {limit}，在系统编辑器里保存后不会传回服务器");
            return window.push_notification(Notification::warning(note), cx);
        }
        let note = format!("在系统编辑器里保存“{name}”后，会自动传回服务器");
        window.push_notification(Notification::info(note), cx);
        let id = self.next_edit;
        self.next_edit += 1;
        let watch = Watch { id, name: name.clone(), source, copy, sent };
        let task = cx.spawn_in(window, async move |this, cx| watch.run(this, cx).await);
        self.edits.push(Edit { id, name, is_unsent: false, _watch: Some(task) });
    }

    fn set_unsent(&mut self, id: usize, is_unsent: bool) {
        if let Some(edit) = self.edits.iter_mut().find(|edit| edit.id == id) {
            edit.is_unsent = is_unsent;
        }
    }
}

impl Watch {
    /// Until the tab is closed: nobody tells when the editor is.
    async fn run(mut self, view: gpui_kit::WeakEntity<FilesView>, cx: &mut AsyncWindowContext) {
        let mut handled = stamp(&self.copy);
        let mut last = handled;
        let mut is_waiting = false;
        loop {
            cx.background_executor().timer(CHECK_INTERVAL).await;
            let copy = self.copy.clone();
            let now = cx.background_executor().spawn(async move { stamp(&copy) }).await;
            // Wait for the program to finish writing.
            let is_settled = now == std::mem::replace(&mut last, now);
            if now.is_none() || now == handled || !is_settled {
                if view.upgrade().is_none() {
                    return;
                }
                continue;
            }
            let copy = self.copy.clone();
            let read = cx.background_executor().spawn(async move { std::fs::read(copy) }).await;
            let Ok(bytes) = read else {
                continue;
            };
            let sent = if self.sent.as_ref() == Some(&bytes) {
                Sent::Yes
            } else {
                let Ok(()) = view.update(cx, |this, _| this.set_unsent(self.id, true)) else {
                    return;
                };
                self.send(bytes, !is_waiting, &view, cx).await
            };
            is_waiting = matches!(sent, Sent::Later);
            if !is_waiting {
                handled = now;
            }
            let is_unsent = !matches!(sent, Sent::Yes);
            if view.update(cx, |this, _| this.set_unsent(self.id, is_unsent)).is_err() {
                return;
            }
        }
    }

    async fn send(
        &mut self,
        bytes: Vec<u8>,
        is_first: bool,
        view: &gpui_kit::WeakEntity<FilesView>,
        cx: &mut AsyncWindowContext,
    ) -> Sent {
        let name = self.name.clone();
        let Ok(Some(files)) = view.read_with(cx, |this, _| this.remote()) else {
            if is_first {
                self.tell(format!("连接已断开，重新连接后会把“{name}”传回服务器"), true, cx);
            }
            return Sent::Later;
        };
        let mut expected = self.sent.clone();
        loop {
            let (files, path) = (files.clone(), self.source.clone());
            let (expected_now, written, connection) = (expected.take(), bytes.clone(), files.clone());
            // A task of its own: closing the tab must not stop it halfway.
            let result = ssh::run(async move {
                tokio::spawn(async move { files.replace(path, expected_now, written).await }).await
            });
            match result.await {
                Ok(Ok(Ok(()))) => {
                    self.sent = Some(bytes);
                    self.tell(format!("“{name}”已传回服务器"), false, cx);
                    let folder = parent(&self.source);
                    let _ = view.update_in(cx, |this, window, cx| {
                        if folder.as_ref() == Some(&this.folder) {
                            this.reload(window, cx);
                        }
                    });
                    return Sent::Yes;
                }
                Ok(Ok(Err(FileError::Changed))) => {
                    if !self.may_overwrite(view, cx).await {
                        return Sent::No;
                    }
                }
                Ok(Ok(Err(error))) => {
                    if matches!(error, FileError::Unfinished(_)) {
                        self.sent = None;
                    }
                    if connection.is_closed() {
                        return Sent::Later;
                    }
                    self.tell(format!("没能把“{name}”传回服务器：{error}。请在编辑器里再保存一次"), true, cx);
                    return Sent::No;
                }
                _ => return Sent::Later,
            }
        }
    }

    async fn may_overwrite(&self, view: &gpui_kit::WeakEntity<FilesView>, cx: &mut AsyncWindowContext) -> bool {
        let (answer, answered) = oneshot::channel();
        let title = format!("“{}”在服务器上变了", self.name);
        let asked = view.update_in(cx, |_, window, cx| {
            let answer = RefCell::new(Some(answer));
            let detail = "打开之后，它在服务器上被修改或删除过。用系统编辑器里保存的内容覆盖，会丢掉那边的改动。";
            confirm(title, detail.into(), Answer::Destroy("覆盖"), window, cx, move |_, _| {
                if let Some(answer) = answer.take() {
                    // Nobody waits if the tab was closed.
                    let _ = answer.send(());
                }
            });
        });
        // Closing the question another way drops the answer.
        asked.is_ok() && answered.await.is_ok()
    }

    fn tell(&self, text: String, is_problem: bool, cx: &mut AsyncWindowContext) {
        // Without the window there is nobody to tell.
        let _ = cx.update(|window, cx| {
            let note = if is_problem { Notification::warning(text) } else { Notification::success(text) };
            window.push_notification(note, cx);
        });
    }
}
