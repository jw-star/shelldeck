//! Asks what to export, and whether to protect the file with a password.

mod choice;

use std::collections::{BTreeMap, HashSet};

use gpui_kit::{
    App, Context, Entity, IntoElement, Render, Window,
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputState},
        notification::Notification,
        v_flex,
    },
    div, prelude::*,
};

use choice::Choice;

use super::{collect, in_background, text};
use crate::{
    backup::{self, Backup, SHORTEST_PASSWORD},
    files::home_dir,
    ssh::client::Secret,
    ui::{caption, scaled},
};

const WIDTH: f32 = 480.;

struct ExportForm {
    /// All there is, without the passwords.
    backup: Backup,
    choice: Choice,
    with_secrets: bool,
    with_preferences: bool,
    is_protected: bool,
    password: Entity<InputState>,
    again: Entity<InputState>,
    is_busy: bool,
    error: Option<String>,
}

/// What is ticked, still without the passwords.
fn chosen(all: &Backup, ids: &HashSet<String>, with_preferences: bool) -> Result<Backup, String> {
    let book = backup::pick(&all.book, ids);
    if book.profiles.is_empty() && !with_preferences {
        return Err("还没有勾选要导出的内容".into());
    }
    let settings = if with_preferences { all.clone() } else { Backup::default() };
    Ok(Backup { book, ..settings })
}

/// The password for the file, if it is to have one.
fn protection(is_protected: bool, password: &str, again: &str) -> Result<Option<Secret>, String> {
    if !is_protected {
        return Ok(None);
    }
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("导出密码至少要 {SHORTEST_PASSWORD} 个字符"));
    }
    if password != again {
        return Err("两次输入的导出密码不一样".into());
    }
    Ok(Some(Secret::new(password)))
}

fn today() -> String {
    let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system());
    now.strftime("%Y-%m-%d").to_string()
}

impl ExportForm {
    fn new(backup: Backup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut masked = |hint: String| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(true))
        };
        Self {
            choice: Choice::all(&backup.book),
            backup,
            with_secrets: true,
            with_preferences: true,
            is_protected: false,
            password: masked(format!("至少 {SHORTEST_PASSWORD} 个字符")),
            again: masked("再输入一次".into()),
            is_busy: false,
            error: None,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let (password, again) = (self.password.read(cx).value(), self.again.read(cx).value());
        let checked = chosen(&self.backup, self.choice.ids(), self.with_preferences)
            .and_then(|backup| Ok((backup, protection(self.is_protected, &password, &again)?)));
        let (backup, password) = match checked {
            Ok(checked) => checked,
            Err(error) => {
                self.error = Some(error);
                return cx.notify();
            }
        };
        self.error = None;
        self.is_busy = true;
        cx.notify();
        let name = format!("ShellDeck-{}.json", today());
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("导出配置")
            .set_directory(home_dir())
            .set_file_name(name)
            .add_filter("ShellDeck 配置", &["json"]);
        let with_secrets = self.with_secrets;
        cx.spawn_in(window, async move |this, cx| {
            let result = match dialog.save_file().await {
                Some(file) => {
                    let path = file.path().to_owned();
                    let name = file.file_name();
                    let written = in_background(move || {
                        let secrets = if with_secrets { collect(&backup.book)? } else { BTreeMap::new() };
                        backup::write(&path, &Backup { secrets, ..backup }, password.as_ref()).map_err(text)
                    });
                    Some(written.await.map(|()| name))
                }
                None => None,
            };
            // The form may have been closed.
            let _ = this.update_in(cx, |this, window, cx| this.finish(result, window, cx));
        })
        .detach();
    }

    /// `None` when no file was chosen.
    fn finish(&mut self, result: Option<Result<String, String>>, window: &mut Window, cx: &mut Context<Self>) {
        self.is_busy = false;
        cx.notify();
        match result {
            None => {}
            Some(Err(error)) => self.error = Some(error),
            Some(Ok(name)) => {
                window.close_dialog(cx);
                window.push_notification(Notification::success(format!("已导出到“{name}”")), cx);
            }
        }
    }
}

impl Render for ExportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_connections = !self.backup.book.profiles.is_empty();
        v_flex()
            .gap_3()
            .when(has_connections, |form| {
                form.child(self.render_choices(cx)).child(
                    Checkbox::new("export-secrets")
                        .label("保存的密码")
                        .checked(self.with_secrets)
                        .disabled(self.is_busy)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.with_secrets = *checked;
                            cx.notify();
                        })),
                )
            })
            .child(
                Checkbox::new("export-preferences")
                    .label("主题和设置")
                    .checked(self.with_preferences)
                    .disabled(self.is_busy)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.with_preferences = *checked;
                        this.error = None;
                        cx.notify();
                    })),
            )
            .child(caption("私钥只导出文件路径，不含私钥本身。换电脑后，主机指纹需要重新确认。", cx))
            .child(
                Checkbox::new("protect-file")
                    .label("给文件加密码")
                    .checked(self.is_protected)
                    .disabled(self.is_busy)
                    .on_change(cx.listener(|this, checked: &bool, window, cx| {
                        this.is_protected = *checked;
                        this.error = None;
                        if *checked {
                            this.password.update(cx, |input, cx| input.focus(window, cx));
                        }
                        cx.notify();
                    })),
            )
            .when(self.is_protected, |form| {
                form.child(Input::new(&self.password).mask_toggle())
                    .child(Input::new(&self.again).mask_toggle())
                    .child(caption("导入时要输入这个密码。忘了就打不开，也无法找回。", cx))
            })
            .when(!self.is_protected && self.with_secrets && !self.choice.ids().is_empty(), |form| {
                form.child(caption("不加密码的话，拿到文件的人能还原出里面的服务器密码，请不要随意转发。", cx))
            })
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-export")
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export")
                            .primary()
                            .label("导出…")
                            .loading(self.is_busy)
                            .disabled(self.is_busy)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}

pub(super) fn open(backup: Backup, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| ExportForm::new(backup, window, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        let entered = form.clone();
        dialog.title("导出配置").w(scaled(WIDTH, cx)).child(form.clone()).on_ok(move |_, window, cx| {
            entered.update(cx, |form, cx| form.submit(window, cx));
            // It closes by itself when the file is written.
            false
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{preferences::Preferences, store::Book};

    #[test]
    fn only_what_is_ticked_is_exported() {
        let all = Backup {
            book: Book::default().with_group("a"),
            theme: Some("nord".into()),
            preferences: Some(Preferences::default()),
            ..Backup::default()
        };
        let none = HashSet::new();
        assert_eq!(chosen(&all, &none, true).unwrap(), all);
        assert!(chosen(&all, &none, false).is_err());
    }

    #[test]
    fn a_file_is_only_protected_with_a_good_password() {
        assert_eq!(protection(false, "", ""), Ok(None));
        assert_eq!(protection(true, "密码密码密码密码", "密码密码密码密码"), Ok(Some(Secret::new("密码密码密码密码"))));
        assert!(protection(true, "", "").is_err());
        assert!(protection(true, "1234567", "1234567").is_err());
        assert!(protection(true, "12345678", "12345679").is_err());
    }
}
