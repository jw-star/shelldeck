//! The saved connections: a card for each group, a row for each connection.

use gpui_kit::{
    Context, Div, FontWeight, IntoElement, Pixels, SharedString, Window,
    assets::IconName as AllIcons,
    component::{
        ActiveTheme as _, ElementExt as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{ContextMenuExt as _, PopupMenuItem},
        v_flex,
    },
    div, prelude::*, px,
};

use super::{ConnectionsEvent, ConnectionsView, address, copy_label, matches, note, store_secret};
use crate::{
    secrets,
    store::Profile,
    ui::{caption, dp, editor::SecretChange},
};

pub(super) const UNGROUPED: &str = "未分组";
const ROW_HEIGHT: f32 = 54.;
/// Fits the buttons, so that nothing moves when they appear.
const ACTIONS_WIDTH: f32 = 132.;

/// Where a row is in its card, whose corners are round.
#[derive(Clone, Copy)]
struct Place {
    first: bool,
    last: bool,
}

impl Place {
    /// The radius at the top and at the bottom, inside a border of one pixel.
    fn corners(self, card: Pixels) -> (Pixels, Pixels) {
        let inner = (card - px(1.)).max(px(0.));
        let round = |is_edge: bool| if is_edge { inner } else { px(0.) };
        (round(self.first), round(self.last))
    }
}

/// What is unusual about the way to the server. Most log in with a password.
fn marks(profile: &Profile) -> Vec<(AllIcons, &'static str)> {
    let key = profile.key_file.as_ref().map(|_| (AllIcons::KeyRound, "私钥"));
    let proxy = profile.proxy.as_ref().map(|_| (AllIcons::Waypoints, "代理"));
    key.into_iter().chain(proxy).collect()
}

fn render_marks(profile: &Profile, cx: &Context<ConnectionsView>) -> Div {
    h_flex().gap_3().justify_end().children(marks(profile).into_iter().map(|(icon, label)| {
        h_flex()
            .gap_1()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(icon).xsmall())
            .child(caption(label, cx))
    }))
}

impl ConnectionsView {
    pub(super) fn render_group(&self, group: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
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
        let card = (!collapsed && count > 0).then(|| {
            let rows = profiles.into_iter().enumerate().map(|(index, profile)| {
                self.render_profile(profile, Place { first: index == 0, last: index + 1 == count }, cx)
            });
            v_flex()
                .rounded(cx.theme().radius_lg)
                .border_1()
                .border_color(cx.theme().border)
                .children(rows.collect::<Vec<_>>())
        });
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
        Some(v_flex().gap_1().child(header).children(card))
    }

    fn render_profile(&self, profile: &Profile, place: Place, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = self.selected.as_deref() == Some(&profile.id);
        let muted = cx.theme().muted_foreground;
        let is_copied = self.copied.as_ref().is_some_and(|(id, _)| *id == profile.id);
        let copy_label = copy_label(&profile.host);
        let (clicked, menu_profile) = (profile.clone(), profile.clone());
        let view = cx.entity();
        let (top, bottom) = place.corners(cx.theme().radius_lg);
        h_flex()
            .id(SharedString::from(format!("profile-{}", profile.id)))
            .group("profile")
            .h(dp(ROW_HEIGHT))
            .px_4()
            .gap_3()
            .rounded_t(top)
            .rounded_b(bottom)
            .when(!place.first, |row| row.border_t_1().border_color(cx.theme().border))
            .cursor_pointer()
            .when(selected, |row| {
                let reveal = self.reveal_row();
                row.bg(cx.theme().selection).on_prepaint(move |bounds, window, _| reveal(bounds, window))
            })
            .when(!selected, |row| row.hover(|style| style.bg(cx.theme().list_hover)))
            .child(Icon::new(IconName::SquareTerminal).small().text_color(muted))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().line_height(dp(22.)).child(profile.title().to_owned()))
                    .children(note::render(profile, cx)),
            )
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
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(dp(ACTIONS_WIDTH))
                    .child(
                        render_marks(profile, cx)
                            .absolute()
                            .inset_0()
                            .when(is_copied, |marks| marks.invisible())
                            .group_hover("profile", |style| style.invisible()),
                    )
                    .child(
                        self.render_actions(profile, is_copied, copy_label, cx)
                            // The check mark stays when the mouse moves on.
                            .when(!is_copied, |buttons| {
                                buttons.invisible().group_hover("profile", |style| style.visible())
                            }),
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

    fn render_actions(&self, profile: &Profile, is_copied: bool, copy_label: &'static str, cx: &Context<Self>) -> Div {
        let (connected, edited, copied) = (profile.clone(), profile.clone(), profile.clone());
        h_flex()
            .gap_1()
            .justify_end()
            .child(
                Button::new(SharedString::from(format!("copy-{}", profile.id)))
                    .ghost()
                    .small()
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
                    .small()
                    .icon(Icon::new(AllIcons::Pencil))
                    .tooltip("编辑")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.edit(Some(edited.clone()), String::new(), window, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("connect-{}", profile.id)))
                    .primary()
                    .small()
                    .label("连接")
                    .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        // A double click here means one connection, too.
                        if event.click_count() > 1 {
                            return;
                        }
                        this.selected = Some(connected.id.clone());
                        cx.emit(ConnectionsEvent::Connect(connected.clone()));
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::proxy::{ProxyKind, ProxyServer};

    #[test]
    fn only_the_ends_of_a_card_are_round() {
        let corners = |first, last| Place { first, last }.corners(px(9.));
        assert_eq!(corners(true, false), (px(8.), px(0.)));
        assert_eq!(corners(false, false), (px(0.), px(0.)));
        assert_eq!(corners(true, true), (px(8.), px(8.)));
        assert_eq!(Place { first: true, last: true }.corners(px(0.)), (px(0.), px(0.)));
    }

    #[test]
    fn a_plain_password_login_is_not_marked() {
        let plain = Profile {
            id: "a".into(),
            name: String::new(),
            group: String::new(),
            host: "h".into(),
            port: 22,
            user: "root".into(),
            key_file: None,
            proxy: None,
            note: String::new(),
        };
        let labels = |profile: &Profile| marks(profile).into_iter().map(|(_, label)| label).collect::<Vec<_>>();
        assert!(labels(&plain).is_empty());
        let proxy = ProxyServer { kind: ProxyKind::Http, host: "p".into(), port: 1, user: None };
        let both = Profile { key_file: Some("k".into()), proxy: Some(proxy), ..plain };
        assert_eq!(labels(&both), ["私钥", "代理"]);
    }
}
