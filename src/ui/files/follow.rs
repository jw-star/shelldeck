//! The file pane goes where the terminal goes, if that is switched on. Only a
//! change in the terminal moves it: a folder opened here stays open.

use super::*;
use crate::{assets, ssh::cwd::TerminalFolder};

#[derive(Default)]
pub(super) struct Follow {
    session: Option<Session>,
    /// What the switch said last.
    is_on: bool,
    is_unsupported: bool,
    /// Where the terminal went before the files were there to follow.
    pub(super) early: Option<RemotePath>,
    watching: Option<Task<()>>,
}

impl FilesView {
    pub(super) fn follow_session(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.follow = Follow { session: Some(session), ..Follow::default() };
        self.follow.is_on = self.layout.read(cx).follow_terminal;
        // After a reconnect the new shell is at home, but the user was here.
        let is_reconnect = !self.folder.is_empty();
        self.watch_terminal(is_reconnect, window, cx);
    }

    /// Call when the switch may have been used.
    pub(super) fn follow_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_on = self.layout.read(cx).follow_terminal;
        if is_on != self.follow.is_on {
            self.follow.is_on = is_on;
            self.watch_terminal(false, window, cx);
        }
    }

    /// Goes to where the terminal is right away, unless it `stays` until the
    /// terminal moves.
    fn watch_terminal(&mut self, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.follow.watching = None;
        let is_wanted = self.follow.is_on && !self.follow.is_unsupported;
        let Some(session) = self.follow.session.clone().filter(|_| is_wanted) else {
            return;
        };
        self.follow.watching = Some(cx.spawn_in(window, async move |this, cx| {
            let watched = ssh::run(async move { session.watch_terminal_folder().await }).await;
            let mut folders = match watched {
                Ok(Ok(folders)) => folders,
                Ok(Err(error)) => {
                    // The tab may have been closed.
                    let _ = cx.update(|window, cx| {
                        notify_error(format!("无法跟随终端目录：{error}"), window, cx);
                    });
                    return;
                }
                // The connection is gone; the session view says so.
                Err(_) => return,
            };
            let mut stays = stays;
            while let Some(folder) = folders.recv().await {
                let is_first = std::mem::take(&mut stays);
                let moved = this.update_in(cx, |this, window, cx| match folder {
                    TerminalFolder::At(_) if is_first => {}
                    TerminalFolder::At(folder) => this.terminal_moved(folder.into(), window, cx),
                    TerminalFolder::Unsupported => {
                        this.follow.is_unsupported = true;
                        cx.notify();
                    }
                });
                if moved.is_err() {
                    return;
                }
            }
        }));
    }

    fn terminal_moved(&mut self, folder: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote().is_none() {
            self.follow.early = Some(folder);
        } else if folder != self.folder || self.opening.is_some() {
            self.go_to(folder, window, cx);
        }
    }

    pub(super) fn render_follow_switch(&self, offline: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_on = self.layout.read(cx).follow_terminal;
        let is_unsupported = self.follow.is_unsupported;
        let tip = match (is_unsupported, is_on) {
            (true, _) => "这台服务器没有 /proc，无法跟随终端目录",
            (false, true) => "正在跟随终端目录，点击关闭",
            (false, false) => "跟随终端目录：终端 cd 到哪里，这里就跳到哪里",
        };
        Button::new("follow-terminal")
            .ghost()
            .small()
            .icon(Icon::empty().path(assets::FOLDER_TERMINAL))
            .selected(is_on && !is_unsupported)
            .disabled(offline || is_unsupported)
            .tooltip(tip)
            .on_click(cx.listener(|this, _, window, cx| {
                this.layout.update(cx, |layout, cx| layout.toggle_follow_terminal(cx));
                if let Err(error) = this.layout.read(cx).save() {
                    notify_error(format!("开关已切换，但没能保存：{error}"), window, cx);
                }
            }))
    }
}
