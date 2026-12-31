//! Exporting all connections and preferences to a file, and importing one.

mod export;
mod import;

use std::path::PathBuf;

use gpui_kit::{
    App, Context, IntoElement, Window,
    component::{
        IconName, WindowExt as _,
        button::{Button, ButtonVariants as _},
        menu::{DropdownMenu as _, PopupMenuItem},
        notification::Notification,
    },
};

use super::ConnectionsView;
use crate::{
    backup::{self, Backup, BackupError},
    preferences, secrets,
    ssh::{self, client::Secret},
    store::{Book, Profile},
    themes,
    ui::notify_error,
};

/// The disk and the encryption take their time, and old passwords may still be
/// in the keychain, which can ask first.
async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = ssh::run(async move { tokio::task::spawn_blocking(work).await });
    match done.await {
        Ok(Ok(result)) => result,
        _ => Err("操作中断了，请重试".into()),
    }
}

fn text(error: BackupError) -> String {
    error.to_string()
}

/// All or nothing: a file that lacks some passwords would be a bad surprise.
fn collect(book: &Book) -> Result<std::collections::BTreeMap<String, backup::Secrets>, String> {
    let load = |id: &str, profile: &Profile| {
        secrets::load(id).map_err(|error| {
            format!("没有导出：读不出“{}”的密码（{error}）", profile.title())
        })
    };
    let mut found = std::collections::BTreeMap::new();
    for profile in &book.profiles {
        let login = load(&profile.id, profile)?;
        let proxy = match profile.proxy {
            Some(_) => load(&secrets::proxy_id(&profile.id), profile)?,
            None => None,
        };
        if login.is_some() || proxy.is_some() {
            found.insert(profile.id.clone(), backup::Secrets { login, proxy });
        }
    }
    Ok(found)
}

/// Tries all of them. The error is about those that failed.
fn store(changes: Vec<(String, Option<Secret>)>) -> Result<(), String> {
    let errors: Vec<_> = changes
        .into_iter()
        .filter_map(|(id, secret)| {
            let result = match secret {
                Some(secret) => secrets::save(&id, &secret),
                None => secrets::delete(&id),
            };
            result.err()
        })
        .collect();
    match errors.first() {
        None => Ok(()),
        Some(error) => {
            Err(format!("连接已导入，但有 {} 个密码没能保存：{error}", errors.len()))
        }
    }
}

impl ConnectionsView {
    pub(super) fn render_backup_menu(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        Button::new("backup-menu")
            .ghost()
            .icon(IconName::Ellipsis)
            .tooltip("导入和导出")
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                    let view = view.clone();
                    PopupMenuItem::new(label)
                        .on_click(move |_, window, cx| view.update(cx, |this, cx| run(this, window, cx)))
                };
                menu.item(item("导入配置…", Self::pick_import)).item(item("导出配置…", Self::ask_export))
            })
    }

    /// Nothing can be saved, and what is on screen is not what is in the file.
    fn is_usable(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.damaged.is_some() {
            notify_error("连接配置文件已损坏，请先修复或移走它", window, cx);
        }
        self.damaged.is_none()
    }

    fn ask_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_usable(window, cx) {
            let backup = Backup {
                book: self.book.clone(),
                theme: themes::chosen(cx).map(|look| look.id.to_owned()),
                preferences: Some(preferences::current(cx).clone()),
                ..Backup::default()
            };
            export::open(backup, window, cx);
        }
    }

    fn pick_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_usable(window, cx) {
            return;
        }
        let dialog =
            rfd::AsyncFileDialog::new().set_title("导入配置").add_filter("ShellDeck 配置", &["json"]);
        cx.spawn_in(window, async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path: PathBuf = file.path().to_owned();
            let contents = in_background(move || backup::read(&path).map_err(text)).await;
            // The window may have been closed.
            let _ = this.update_in(cx, |this, window, cx| match contents {
                Ok(contents) => import::open(contents, this.book.clone(), cx.entity(), window, cx),
                Err(error) => notify_error(format!("无法导入：{error}"), window, cx),
            });
        })
        .detach();
    }

    fn import(&mut self, backup: &Backup, with_preferences: bool, window: &mut Window, cx: &mut Context<Self>) {
        let merged = backup::merge(&self.book, backup);
        if !self.save(merged.book.clone(), window, cx) {
            return;
        }
        if with_preferences && let Err(error) = use_preferences(backup, window, cx) {
            notify_error(format!("无法保存设置：{error}"), window, cx);
        }
        let done = format!("导入完成。{}", import::summary(&merged, backup));
        let changes = merged.secrets;
        cx.spawn_in(window, async move |_, cx| {
            let stored = in_background(move || store(changes)).await;
            let _ = cx.update(|window, cx| match stored {
                Ok(()) => window.push_notification(Notification::success(done), cx),
                Err(error) => notify_error(error, window, cx),
            });
        })
        .detach();
    }
}

fn use_preferences(backup: &Backup, window: &Window, cx: &mut App) -> std::io::Result<()> {
    let Some(preferences) = backup.preferences.clone() else {
        return Ok(());
    };
    let look = backup.theme.as_deref().and_then(themes::find);
    // A look this version does not know changes nothing.
    if look.is_some() || backup.theme.is_none() {
        themes::choose(look, window, cx)?;
    }
    preferences::change(cx, |here| preferences::Preferences {
        download_folder: here.download_folder,
        ..preferences
    })
}
