//! The connection manager: groups, saved connections, double-click to connect.

mod backup;
mod keys;
mod note;
mod recent;
mod row;

use std::{cell::Cell, collections::HashSet, net::IpAddr, rc::Rc};

use gpui_kit::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, Render, ScrollHandle,
    Subscription, Task, Window, actions,
    assets::IconName as AllIcons,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        input::{Input, InputEvent, InputState, MoveDown, MoveUp},
        scroll::ScrollableElement as _,
        v_flex,
    },
    div, prelude::*,
};

use recent::Recent;
use row::UNGROUPED;

use super::{
    caption, dp, scaled,
    editor::{self, SecretChange},
    notify_error,
    vitals::COPIED_MARK,
};
use crate::{
    files::data_dir, recent::RecentStore, secrets,
    shortcuts,
    ssh,
    store::{Book, Profile, Store, new_id},
};

const KEY_CONTEXT: &str = "Connections";
/// Below this, the page has room for two cards in a row, not four.
const NARROW: f32 = 820.;

actions!(connections, [NewConnection]);

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(shortcuts::NEW_CONNECTION.keys(), NewConnection, None)]);
}

pub enum ConnectionsEvent {
    Connect(Profile),
}

pub struct ConnectionsView {
    store: Store,
    book: Book,
    /// Set when the file could not be read. Nothing is saved until it can be.
    damaged: Option<String>,
    collapsed: HashSet<String>,
    selected: Option<String>,
    scroll: ScrollHandle,
    /// The marked row was chosen with a key and may be out of sight.
    reveal: Rc<Cell<bool>>,
    recent: Recent,
    /// The connection whose address was just copied, until its check mark goes.
    copied: Option<(String, Task<()>)>,
    filter: Entity<InputState>,
    _filter_events: Subscription,
}

impl EventEmitter<ConnectionsEvent> for ConnectionsView {}

impl Focusable for ConnectionsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl ConnectionsView {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称、地址或备注（↑↓ 选择，回车连接）"));
        let filter_events = cx.subscribe_in(&filter, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => this.connect_chosen(cx),
            _ => cx.notify(),
        });
        let (book, damaged) = match store.load() {
            Ok(book) => (book, None),
            Err(error) => (Book::default(), Some(error.to_string())),
        };
        Self {
            store,
            book,
            damaged,
            collapsed: HashSet::new(),
            selected: None,
            scroll: ScrollHandle::new(),
            reveal: Rc::default(),
            recent: Recent::new(RecentStore::new(data_dir().join("recent.json"))),
            copied: None,
            filter,
            _filter_events: filter_events,
        }
    }

    fn save(&mut self, book: Book, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.damaged.is_some() {
            notify_error("连接配置文件已损坏，请先修复或移走它", window, cx);
            return false;
        }
        if let Err(error) = self.store.save(&book) {
            notify_error(format!("无法保存连接：{error}"), window, cx);
            return false;
        }
        self.book = book;
        cx.notify();
        true
    }

    /// What is searched for, empty without a search.
    fn needle(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_lowercase()
    }

    pub fn edit(
        &mut self,
        original: Option<Profile>,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        let groups = self.book.groups.clone();
        editor::open(original, group, groups, window, cx, move |profile, changes, window, cx| {
            // The window is open, so its main view is too.
            let _ = view.update(cx, |this, cx| {
                let id = profile.id.clone();
                if this.save(this.book.with_profile(profile), window, cx) {
                    this.selected = Some(id.clone());
                    store_secret(secrets::proxy_id(&id), changes.proxy, window, cx);
                    store_secret(id, changes.login, window, cx);
                }
            });
        });
    }

    fn copy_host(&mut self, profile: Profile, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(profile.host));
        let unmark = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_MARK).await;
            // The window may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((profile.id, unmark));
        cx.notify();
    }

    /// The copy has no saved passwords. The login is asked for on connecting, the
    /// proxy's has to be entered in the form.
    fn duplicate(&mut self, profile: &Profile, window: &mut Window, cx: &mut Context<Self>) {
        let copy = Profile {
            id: new_id(),
            name: format!("{} 副本", profile.title()),
            ..profile.clone()
        };
        let id = copy.id.clone();
        if self.save(self.book.with_profile(copy), window, cx) {
            self.selected = Some(id);
        }
    }

    fn ask_delete(&mut self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (view, id) = (view.clone(), profile.id.clone());
            dialog
                .title(format!("删除连接“{}”？", profile.title()))
                .description("保存的密码也会一起删除。")
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("删除")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("取消")
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this.save(this.book.without_profile(&id), window, cx) {
                            store_secret(secrets::proxy_id(&id), SecretChange::Forget, window, cx);
                            store_secret(id.clone(), SecretChange::Forget, window, cx);
                        }
                    });
                    true
                })
        });
    }

    /// Names a new group, or renames `current`.
    fn ask_group(&mut self, current: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let initial = current.clone().unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let first_build = Cell::new(true);
        let title = if current.is_some() { "重命名分组" } else { "新建分组" };
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if first_build.replace(false) {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            let (view, field, current) = (view.clone(), input.clone(), current.clone());
            dialog
                .title(title)
                .child(Input::new(&input))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("确定")
                        .cancel_text("取消")
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| {
                    let name = field.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        return false;
                    }
                    let _ = view.update(cx, |this, cx| {
                        let book = match &current {
                            Some(current) => this.book.with_renamed_group(current, &name),
                            None => this.book.with_group(&name),
                        };
                        this.save(book, window, cx);
                    });
                    true
                })
        });
    }

    /// Finding a connection and adding one, in one line.
    fn render_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let search = div()
            .flex_1()
            .min_w_0()
            // Before the field, which would move its caret.
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.move_selection(false, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.move_selection(true, cx);
            }))
            .child(Input::new(&self.filter).prefix(Icon::new(IconName::Search).small()).cleanable(true));
        h_flex()
            .gap_2()
            .child(search)
            .child(
                Button::new("new-connection")
                    .primary()
                    .icon(IconName::Plus)
                    .label("新建连接")
                    .on_click(cx.listener(|this, _, window, cx| this.edit(None, String::new(), window, cx))),
            )
            .child(
                Button::new("new-group")
                    .icon(Icon::new(AllIcons::FolderPlus))
                    .label("新建分组")
                    .on_click(cx.listener(|this, _, window, cx| this.ask_group(None, window, cx))),
            )
            .child(self.render_backup_menu(cx))
    }

    fn render_empty(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let filtering = !self.filter.read(cx).value().trim().is_empty();
        v_flex()
            .py(dp(56.))
            .gap_2()
            .items_center()
            .text_color(cx.theme().muted_foreground)
            .child(if filtering { "没有匹配的连接" } else { "还没有保存的连接" })
            .when(!filtering, |empty| {
                empty.child(caption("点“新建连接”添加第一台服务器，之后双击就能连上", cx))
            })
    }
}

/// From top to bottom, with the ungrouped connections last.
fn groups(book: &Book) -> Vec<&str> {
    book.groups.iter().map(String::as_str).chain([""]).collect()
}

fn matches(profile: &Profile, needle: &str) -> bool {
    [&profile.name, &profile.host, &profile.user, &profile.group, &profile.note]
        .iter()
        .any(|text| text.to_lowercase().contains(needle))
}

fn address(profile: &Profile) -> String {
    let port = if profile.port == 22 { String::new() } else { format!(":{}", profile.port) };
    format!("{}@{}{port}", profile.user, profile.host)
}

fn copy_label(host: &str) -> &'static str {
    if host.parse::<IpAddr>().is_ok() { "复制 IP" } else { "复制域名" }
}

/// Off the main thread: this may delete an old password from the keychain, too,
/// which can block on a system prompt.
pub fn store_secret(id: String, change: SecretChange, window: &mut Window, cx: &mut App) {
    let work = move || match change {
        SecretChange::Keep => Ok(()),
        SecretChange::Set(secret) => secrets::save(&id, &secret),
        SecretChange::Forget => secrets::delete(&id),
    };
    let done = ssh::run(async move { tokio::task::spawn_blocking(work).await });
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Err(error))) = done.await {
                // The window may have closed in the meantime.
                let _ = cx.update(|window, cx| {
                    notify_error(format!("无法更新保存的密码：{error}"), window, cx);
                });
            }
        })
        .detach();
}

impl Render for ConnectionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: Vec<_> =
            groups(&self.book).into_iter().filter_map(|group| self.render_group(group, cx)).collect();
        let is_empty = groups.is_empty();
        let is_narrow = window.viewport_size().width < scaled(NARROW, cx);
        // A search looks through all of them already.
        let is_filtering = !self.filter.read(cx).value().trim().is_empty();
        let recent = if is_filtering { None } else { self.render_recent(is_narrow, cx) };
        let content = v_flex()
            .w_full()
            .max_w(dp(960.))
            .mx_auto()
            .px_6()
            .py_6()
            .gap_4()
            .child(self.render_bar(cx))
            .children(self.damaged.as_ref().map(|error| {
                div().text_sm().text_color(cx.theme().danger).child(format!(
                    "连接配置文件无法读取（{error}）。修复或移走它之前，不会写入任何改动。"
                ))
            }))
            .children(recent)
            .children(groups)
            .when(is_empty, |page| page.child(self.render_empty(cx)));
        div()
            .key_context(KEY_CONTEXT)
            .size_full()
            .bg(cx.theme().background)
            .child(
                div()
                    .id("connections-page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .vertical_scrollbar(&self.scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_button_says_what_it_copies() {
        assert_eq!(copy_label("10.0.0.1"), "复制 IP");
        assert_eq!(copy_label("fe80::1"), "复制 IP");
        assert_eq!(copy_label("db.example.com"), "复制域名");
    }
}
