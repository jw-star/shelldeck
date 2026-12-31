//! Asks for the password of an encrypted file, and shows what will change.

use gpui_kit::{
    App, Context, Entity, IntoElement, Render, Window,
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputState},
        v_flex,
    },
    div, prelude::*,
};

use super::{ConnectionsView, in_background, text};
use crate::{
    backup::{self, Backup, Contents, Merged},
    seal::Sealed,
    ssh::client::Secret,
    store::Book,
    ui::{caption, scaled},
};

const WIDTH: f32 = 440.;

enum Step {
    Locked(Sealed),
    Ready(Box<Backup>),
}

struct ImportForm {
    step: Step,
    /// What is here now, to tell what will change.
    book: Book,
    connections: Entity<ConnectionsView>,
    password: Entity<InputState>,
    with_preferences: bool,
    is_busy: bool,
    error: Option<String>,
}

impl ImportForm {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        match &self.step {
            Step::Locked(sealed) => {
                let (sealed, password) = (sealed.clone(), Secret::new(self.password.read(cx).value().to_string()));
                self.unlock(sealed, password, window, cx);
            }
            Step::Ready(backup) => {
                let with_preferences = self.with_preferences;
                self.connections.update(cx, |connections, cx| {
                    connections.import(backup, with_preferences, window, cx);
                });
                window.close_dialog(cx);
            }
        }
    }

    fn unlock(&mut self, sealed: Sealed, password: Secret, window: &mut Window, cx: &mut Context<Self>) {
        self.is_busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let opened = in_background(move || backup::unseal(&sealed, &password).map_err(text)).await;
            // The form may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                match opened {
                    Ok(backup) => this.step = Step::Ready(Box::new(backup)),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_changes(&self, backup: &Backup, cx: &mut Context<Self>) -> gpui_kit::Div {
        let merged = backup::merge(&self.book, backup);
        let passwords = backup.secrets.len();
        v_flex()
            .gap_3()
            .child(div().child(summary(&merged, backup)))
            .when(merged.updated > 0, |form| {
                form.child(caption("更新是指用文件里的内容替换这里的同一个连接。其他连接和分组不受影响。", cx))
            })
            .when(passwords > 0, |form| {
                form.child(caption(format!("其中 {passwords} 个连接带有密码，会一起导入。"), cx))
            })
            .when(backup.preferences.is_some(), |form| {
                form.child(
                    Checkbox::new("with-preferences")
                        .label("同时使用文件里的主题和设置")
                        .checked(self.with_preferences)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.with_preferences = *checked;
                            cx.notify();
                        })),
                )
            })
    }
}

pub(super) fn summary(merged: &Merged, backup: &Backup) -> String {
    let same = backup.book.profiles.len().saturating_sub(merged.added + merged.updated);
    describe(merged.added, merged.updated, same)
}

fn describe(added: usize, updated: usize, same: usize) -> String {
    let parts = [(added, "新增"), (updated, "更新"), (same, "没有变化")];
    let parts: Vec<_> = parts
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{what} {count} 个"))
        .collect();
    if parts.is_empty() { "文件里没有连接。".into() } else { format!("连接：{}。", parts.join("，")) }
}

impl Render for ImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (body, label) = match &self.step {
            Step::Locked(_) => {
                let body = v_flex()
                    .gap_3()
                    .child(div().child("这个文件加了密码，请输入导出时设置的密码。"))
                    .child(Input::new(&self.password).mask_toggle());
                (body, "解锁")
            }
            Step::Ready(backup) => (self.render_changes(backup, cx), "导入"),
        };
        body.children(
            self.error.clone().map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
        )
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("cancel-import")
                        .label("取消")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("import")
                        .primary()
                        .label(label)
                        .loading(self.is_busy)
                        .disabled(self.is_busy)
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                ),
        )
    }
}

pub(super) fn open(
    contents: Contents,
    book: Book,
    connections: Entity<ConnectionsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let password = cx.new(|cx| InputState::new(window, cx).placeholder("导出密码").masked(true));
    let step = match contents {
        Contents::Sealed(sealed) => {
            password.update(cx, |input, cx| input.focus(window, cx));
            Step::Locked(sealed)
        }
        Contents::Open(backup) => Step::Ready(backup),
    };
    let form = cx.new(|_| ImportForm {
        step,
        book,
        connections,
        password,
        with_preferences: true,
        is_busy: false,
        error: None,
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let entered = form.clone();
        dialog.title("导入配置").w(scaled(WIDTH, cx)).child(form.clone()).on_ok(move |_, window, cx| {
            // Closes by itself. Not inside the update, which is of what is shown.
            entered.update(cx, |form, cx| form.submit(window, cx));
            false
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_leaves_out_what_does_not_happen() {
        assert_eq!(describe(2, 0, 1), "连接：新增 2 个，没有变化 1 个。");
        assert_eq!(describe(0, 3, 0), "连接：更新 3 个。");
        assert_eq!(describe(0, 0, 0), "文件里没有连接。");
    }
}
