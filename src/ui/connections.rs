//! The connection manager: groups, saved connections, double-click to connect.

mod keys;
mod recent;

use std::{cell::Cell, collections::HashSet, net::IpAddr, rc::Rc};

use gpui_kit::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding, Render, ScrollHandle, SharedString,
    Subscription, Task, Window, actions,
    component::{
        ActiveTheme as _, ElementExt as _, Icon, IconName, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        input::{Input, InputEvent, InputState, MoveDown, MoveUp},
        menu::{ContextMenuExt as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        v_flex,
    },
    div, prelude::*, svg,
};

use recent::Recent;

use super::{
    caption, dp,
    editor::{self, SecretChange},
    notify_error,
    vitals::COPIED_MARK,
};
use crate::{
    assets, files::data_dir, recent::RecentStore, secrets,
    shortcuts::{self, SECRET_STORE},
    ssh,
    store::{Book, Profile, Store, new_id},
};

const KEY_CONTEXT: &str = "Connections";
const UNGROUPED: &str = "未分组";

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
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称、主机或用户（↑↓ 选择，回车连接）"));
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
                .description(format!("保存在{SECRET_STORE}里的密码也会一起删除。"))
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

    fn render_group(&self, group: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let needle = self.needle(cx);
        let filtering = !needle.is_empty();
        let profiles: Vec<&Profile> =
            self.book.in_group(group).filter(|profile| matches(profile, &needle)).collect();
        if profiles.is_empty() && (filtering || group.is_empty()) {
            return None;
        }
        let collapsed = !filtering && self.collapsed.contains(group);
        let name = if group.is_empty() { UNGROUPED } else { group };
        let count = profiles.len();
        let rows: Vec<_> = if collapsed {
            Vec::new()
        } else {
            profiles.into_iter().map(|profile| self.render_profile(profile, cx)).collect()
        };
        let toggled = group.to_owned();
        let chevron = if collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
        let header = h_flex()
            .id(SharedString::from(format!("group-{group}")))
            .h(dp(28.))
            .gap_1()
            .cursor_pointer()
            .text_color(cx.theme().muted_foreground)
            .hover(|style| style.text_color(cx.theme().foreground))
            .child(Icon::new(chevron).xsmall())
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name.to_owned()))
            .child(caption(count.to_string(), cx).ml_1())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&toggled) {
                    this.collapsed.insert(toggled.clone());
                }
                cx.notify();
            }));
        let (view, group) = (cx.entity(), group.to_owned());
        let header = header.context_menu(move |menu, _, _| {
            let add = (view.clone(), group.clone());
            let menu = menu.item(PopupMenuItem::new("在此新建连接…").on_click(move |_, window, cx| {
                add.0.update(cx, |this, cx| this.edit(None, add.1.clone(), window, cx));
            }));
            if group.is_empty() {
                return menu;
            }
            let (rename, remove) = ((view.clone(), group.clone()), (view.clone(), group.clone()));
            menu.item(PopupMenuItem::new("重命名分组…").on_click(move |_, window, cx| {
                rename.0.update(cx, |this, cx| this.ask_group(Some(rename.1.clone()), window, cx));
            }))
            .item(PopupMenuItem::new("解散分组").on_click(move |_, window, cx| {
                remove.0.update(cx, |this, cx| {
                    this.save(this.book.without_group(&remove.1), window, cx);
                });
            }))
        });
        Some(v_flex().child(header).children(rows))
    }

    fn render_profile(&self, profile: &Profile, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = self.selected.as_deref() == Some(&profile.id);
        let muted = cx.theme().muted_foreground;
        let is_copied = self.copied.as_ref().is_some_and(|(id, _)| *id == profile.id);
        let copy_label = copy_label(&profile.host);
        let (clicked, edited, copied, menu_profile) =
            (profile.clone(), profile.clone(), profile.clone(), profile.clone());
        let view = cx.entity();
        h_flex()
            .id(SharedString::from(format!("profile-{}", profile.id)))
            .group("profile")
            .h(dp(40.))
            .ml(dp(8.))
            .px_3()
            .gap_3()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .when(selected, |row| {
                let reveal = self.reveal_row();
                row.bg(cx.theme().selection).on_prepaint(move |bounds, window, _| reveal(bounds, window))
            })
            .when(!selected, |row| row.hover(|style| style.bg(cx.theme().list_hover)))
            .child(Icon::new(IconName::SquareTerminal).small().text_color(muted))
            .child(div().w(dp(200.)).truncate().child(profile.title().to_owned()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(12.))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(muted)
                    .child(address(profile)),
            )
            .child(caption(if profile.key_file.is_some() { "私钥" } else { "密码" }, cx))
            .child(
                h_flex()
                    .gap_1()
                    // The check mark stays when the mouse moves on.
                    .when(!is_copied, |buttons| {
                        buttons.invisible().group_hover("profile", |style| style.visible())
                    })
                    .child(
                        Button::new(SharedString::from(format!("copy-{}", profile.id)))
                            .ghost()
                            .xsmall()
                            .icon(if is_copied { IconName::Check } else { IconName::Copy })
                            .tooltip(if is_copied { "已复制" } else { copy_label })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy_host(copied.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("edit-{}", profile.id)))
                            .ghost()
                            .xsmall()
                            .label("编辑")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.edit(Some(edited.clone()), String::new(), window, cx);
                            })),
                    ),
            )
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                this.selected = Some(clicked.id.clone());
                if event.click_count() == 2 {
                    cx.emit(ConnectionsEvent::Connect(clicked.clone()));
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let item = |label: &'static str, run: fn(&mut Self, Profile, &mut Window, &mut Context<Self>)| {
                    let (view, profile) = (view.clone(), menu_profile.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| run(this, profile.clone(), window, cx));
                    })
                };
                menu.item(item("连接", |_, profile, _, cx| cx.emit(ConnectionsEvent::Connect(profile))))
                    .item(item(copy_label, |this, profile, _, cx| this.copy_host(profile, cx)))
                    .item(item("编辑…", |this, profile, window, cx| {
                        this.edit(Some(profile), String::new(), window, cx);
                    }))
                    .item(item("复制一份", |this, profile, window, cx| {
                        this.duplicate(&profile, window, cx);
                    }))
                    .item(item("清除已保存的密码", |_, profile, window, cx| {
                        store_secret(secrets::proxy_id(&profile.id), SecretChange::Forget, window, cx);
                        store_secret(profile.id, SecretChange::Forget, window, cx);
                    }))
                    .separator()
                    .item(item("删除…", Self::ask_delete).danger())
            })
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
    [&profile.name, &profile.host, &profile.user, &profile.group]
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

/// The keychain can block on a system prompt, so it is used off the main thread.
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
                // The window may have closed while the keychain was asking.
                let _ = cx.update(|window, cx| {
                    notify_error(format!("无法更新{SECRET_STORE}：{}", secrets::reason(&error)), window, cx);
                });
            }
        })
        .detach();
}

impl Render for ConnectionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: Vec<_> =
            groups(&self.book).into_iter().filter_map(|group| self.render_group(group, cx)).collect();
        let is_empty = groups.is_empty();
        // A search looks through all of them already.
        let is_filtering = !self.filter.read(cx).value().trim().is_empty();
        let recent = if is_filtering { None } else { self.render_recent(cx) };
        let content = v_flex()
            .w_full()
            .max_w(dp(760.))
            .mx_auto()
            .px_6()
            .pt(dp(44.))
            .pb_6()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .items_end()
                    .child(svg().path(assets::MARK).size(dp(34.)).text_color(cx.theme().ring))
                    .child(
                        div()
                            .flex_1()
                            .text_size(dp(26.))
                            .line_height(dp(32.))
                            .font_weight(FontWeight::LIGHT)
                            .child("连接"),
                    )
                    .child(Button::new("new-group").label("新建分组").on_click(cx.listener(
                        |this, _, window, cx| this.ask_group(None, window, cx),
                    )))
                    .child(Button::new("new-connection").primary().label("新建连接").on_click(
                        cx.listener(|this, _, window, cx| this.edit(None, String::new(), window, cx)),
                    )),
            )
            .child(
                div()
                    // Before the field, which would move its caret.
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        cx.stop_propagation();
                        this.move_selection(false, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        cx.stop_propagation();
                        this.move_selection(true, cx);
                    }))
                    .child(Input::new(&self.filter).prefix(Icon::new(IconName::Search).small()).cleanable(true)),
            )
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
