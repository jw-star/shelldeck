//! The window: a tab for the connection manager and one for every session.

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable as _, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, Subscription, Window, actions,
    component::{
        ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex, tooltip::Tooltip, v_flex,
    },
    div, prelude::*, px, svg,
};

use super::{
    confirm_discard, refresh_hover,
    connections::{ConnectionsEvent, ConnectionsView, NewConnection},
    dp,
    layout::Layout,
    session::{SessionEvent, SessionView},
    settings_window,
    theme_menu::theme_button,
};
use crate::{
    assets,
    files::data_dir,
    preferences,
    settings::SettingsStore,
    shortcuts,
    ssh::{Target, hostkeys::HostKeyStore},
    store::{Profile, Store},
    themes, updates,
};

actions!(
    workspace,
    [
        CloseTab, ShowConnections, NextTab, PreviousTab, ToggleVitals, ToggleFiles, ToggleHistory,
        ToggleBar, ToggleFullScreen, FindInTerminal, OpenSettings, Quit
    ]
);

/// Jumps to a tab by position; 0 is the connection manager.
#[derive(Clone, PartialEq, gpui_kit::Action)]
#[action(namespace = workspace, no_json)]
struct SelectTab(usize);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(shortcuts::CLOSE_TAB.keys(), CloseTab, None),
        KeyBinding::new(shortcuts::SETTINGS.keys(), OpenSettings, None),
        KeyBinding::new(shortcuts::CONNECTIONS.keys(), ShowConnections, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-]", NextTab, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-[", PreviousTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new(shortcuts::VITALS.keys(), ToggleVitals, None),
        KeyBinding::new(shortcuts::FILES.keys(), ToggleFiles, None),
        KeyBinding::new(shortcuts::HISTORY.keys(), ToggleHistory, None),
        KeyBinding::new(shortcuts::BAR.keys(), ToggleBar, None),
        KeyBinding::new(shortcuts::FULL_SCREEN.keys(), ToggleFullScreen, None),
        KeyBinding::new(shortcuts::FIND.keys(), FindInTerminal, None),
    ]);
    cx.bind_keys(
        shortcuts::TABS.iter().enumerate().map(|(index, keys)| KeyBinding::new(keys, SelectTab(index), None)),
    );
}

struct Tab {
    view: Entity<SessionView>,
    /// Tells apart tabs with the same name. Stays when another one closes.
    number: usize,
    _changes: Subscription,
}

pub struct Workspace {
    connections: Entity<ConnectionsView>,
    hosts: HostKeyStore,
    layout: Entity<Layout>,
    tabs: Vec<Tab>,
    /// 0 is the connection manager, `n` is `tabs[n - 1]`.
    active: usize,
    _subscriptions: Vec<Subscription>,
}

/// The lowest number that no other tab of this name has.
fn free_number(taken: &[usize]) -> usize {
    (1..).find(|number| !taken.contains(number)).unwrap_or_default()
}

fn suffix(number: usize) -> Option<String> {
    (number > 1).then(|| format!("({number})"))
}

impl Workspace {
    pub fn new(
        store: Store,
        hosts: HostKeyStore,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let connections = cx.new(|cx| ConnectionsView::new(store, window, cx));
        let layout = cx.new(|cx| {
            Layout::new(SettingsStore::new(data_dir().join("settings.json")), cx)
        });
        let subscriptions = vec![
            cx.subscribe_in(&connections, window, |this, _, event, window, cx| match event {
                ConnectionsEvent::Connect(profile) => this.open(
                    profile.target(),
                    Some(profile.clone()),
                    window,
                    cx,
                ),
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                themes::system_changed(window, cx);
            }),
            cx.observe(&layout, |_, _, cx| cx.notify()),
            cx.observe_global::<updates::Updates>(|_, cx| cx.notify()),
            cx.observe_global::<preferences::Current>(|_, cx| cx.notify()),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.layout.update(cx, |layout, cx| layout.window_changed(window, cx));
            }),
        ];
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            // Without the view there is nothing to lose.
            view.update(cx, |this, cx| {
                // The windows of files are of no use without this one.
                this.leave_all(window, cx, |_, cx| cx.quit());
            })
            .is_err()
        });
        // Not on the element, which gets no keys while a dialog is open.
        let view = cx.weak_entity();
        let handle = window.window_handle();
        App::on_action(cx, move |_: &Quit, cx| {
            let view = view.clone();
            // The window is busy with the key right now.
            cx.defer(move |cx| {
                let asked = handle.update(cx, |_, window, cx| {
                    view.update(cx, |this: &mut Self, cx| this.leave_all(window, cx, |_, cx| cx.quit()))
                });
                // Without the window there is nothing to lose.
                if !matches!(asked, Ok(Ok(()))) {
                    cx.quit();
                }
            });
        });
        let mut this = Self {
            connections,
            hosts,
            layout,
            tabs: Vec::new(),
            active: 0,
            _subscriptions: subscriptions,
        };
        match target {
            Some(target) => this.open(target, None, window, cx),
            None => this.select(0, window, cx),
        }
        this
    }

    fn open(
        &mut self,
        target: Target,
        profile: Option<Profile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (hosts, layout) = (self.hosts.clone(), self.layout.clone());
        let id = profile.as_ref().map(|profile| profile.id.clone());
        let view = cx.new(|cx| SessionView::new(target, profile, hosts, layout, window, cx));
        let changes = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            if let (SessionEvent::Connected, Some(id)) = (event, &id) {
                this.connections.update(cx, |connections, cx| connections.connected(id, window, cx));
            }
            cx.notify();
        });
        let title = view.read(cx).title();
        let same_name = self.tabs.iter().filter(|tab| tab.view.read(cx).title() == title);
        let number = free_number(&same_name.map(|tab| tab.number).collect::<Vec<_>>());
        self.tabs.push(Tab { view, number, _changes: changes });
        self.select(self.tabs.len(), window, cx);
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index > self.tabs.len() {
            return;
        }
        self.active = index;
        let focus = match index.checked_sub(1) {
            Some(index) => self.tabs[index].view.focus_handle(cx),
            None => self.connections.focus_handle(cx),
        };
        window.focus(&focus, cx);
        window.set_window_title(&self.title(cx));
        cx.notify();
    }

    fn title(&self, cx: &App) -> SharedString {
        match self.active.checked_sub(1) {
            Some(index) => {
                let Tab { view, number, .. } = &self.tabs[index];
                let title = view.read(cx).title();
                match suffix(*number) {
                    Some(suffix) => format!("{title} {suffix}").into(),
                    None => title,
                }
            }
            None => "ShellDeck".into(),
        }
    }

    fn step(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select((self.active + by) % (self.tabs.len() + 1), window, cx);
    }

    /// Closes a tab, after asking if a file in it has unsaved changes.
    fn ask_close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = index.checked_sub(1).and_then(|tab| self.tabs.get(tab)) else {
            return;
        };
        let unsaved = tab.view.read(cx).unsaved(cx);
        if unsaved.is_empty() {
            return self.close(index, window, cx);
        }
        let session = tab.view.clone();
        self.select(index, window, cx);
        let view = cx.weak_entity();
        confirm_discard(&unsaved, window, cx, move |window, cx| {
            // The window may be gone, and the tab may have moved.
            let _ = view.update(cx, |this, cx| {
                if let Some(tab) = this.tabs.iter().position(|tab| tab.view == session) {
                    this.close(tab + 1, window, cx);
                }
            });
        });
    }

    /// Does what ends all sessions, after asking if there are unsaved changes.
    fn leave_all(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        leave: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        let unsaved: Vec<_> = self.tabs.iter().map(|tab| tab.view.read(cx).unsaved(cx)).collect();
        let Some(first) = unsaved.iter().position(|names| !names.is_empty()) else {
            return leave(window, cx);
        };
        // The question is here, and a file's window may be in front.
        window.activate_window();
        // One question at a time.
        if !window.has_active_dialog(cx) {
            self.select(first + 1, window, cx);
            confirm_discard(&unsaved.concat(), window, cx, leave);
        }
    }

    /// Dropping the view disconnects it.
    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = index.checked_sub(1).filter(|tab| *tab < self.tabs.len()) else {
            return;
        };
        self.tabs.remove(tab);
        let active = if self.active >= index { self.active - 1 } else { self.active };
        // Closing the first session shows the next one, not the manager.
        let active = if active == 0 && index == self.active && !self.tabs.is_empty() { 1 } else { active };
        self.select(active, window, cx);
    }

    fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
        } else if self.active == 0 && self.tabs.is_empty() {
            window.remove_window();
        } else {
            self.ask_close(self.active, window, cx);
        }
    }

    fn render_tab(&self, index: usize, content: AnyElement, cx: &Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let active = self.active == index;
        let theme = cx.theme();
        h_flex()
            .id(("tab", index))
            .group("tab")
            .relative()
            .h_full()
            .px_3()
            .gap_2()
            .text_size(dp(12.5))
            .border_r_1()
            .border_color(theme.border)
            .text_color(if active { theme.foreground } else { theme.muted_foreground })
            .when(active, |tab| {
                tab.bg(theme.background)
                    .child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(theme.ring))
            })
            .when(!active, |tab| tab.hover(|style| style.text_color(theme.foreground)))
            // The title bar would start moving the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.select(index, window, cx);
            }))
            .child(content)
    }

    fn render_session_tab(&self, index: usize, tab: &Tab, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = tab.view.read(cx);
        let session = tab.view.clone();
        let label = h_flex()
            .id(("tab-label", index))
            .h_full()
            .gap_2()
            .min_w_0()
            // As wide for every status, so that the tabs stay in place.
            .child(h_flex().flex_none().size(dp(14.)).justify_center().child(view.status().mark(cx)))
            .child(div().max_w(dp(160.)).truncate().child(view.title()))
            .children(suffix(tab.number).map(|suffix| div().flex_none().child(suffix)))
            .tooltip(move |window, cx| {
                let view = session.read(cx);
                Tooltip::new(format!("{}\n{}", view.title(), view.summary(cx))).build(window, cx)
            });
        self.render_tab(index, label.into_any_element(), cx)
            .child(
                div()
                    .when(self.active != index, |close| {
                        close.invisible().group_hover("tab", |style| style.visible())
                    })
                    .child(
                        Button::new(("close-tab", index))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(shortcuts::CLOSE_TAB.tip("关闭"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.ask_close(index, window, cx);
                            })),
                    ),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.ask_close(index, window, cx)),
            )
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let home = h_flex()
            .gap_2()
            .child(svg().path(assets::MARK).size(dp(15.)).text_color(cx.theme().ring))
            .child("连接");
        let layout = self.layout.read(cx);
        let panes = (self.active > 0).then(|| {
            h_flex()
                .gap_1()
                .px_2()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Button::new("toggle-vitals")
                        .ghost()
                        .small()
                        .icon(IconName::PanelLeft)
                        .selected(layout.show_vitals)
                        .tooltip(shortcuts::VITALS.tip("监控栏"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_vitals(cx))),
                )
                .child(
                    Button::new("toggle-files")
                        .ghost()
                        .small()
                        .icon(IconName::PanelBottom)
                        .selected(layout.show_files)
                        .tooltip(shortcuts::FILES.tip("文件区"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_files(cx))),
                )
        });
        TitleBar::new()
            // Linux only, where its button would close the window without asking.
            .on_close_window(cx.listener(|this, _, window, cx| {
                refresh_hover(window);
                this.leave_all(window, cx, |_, cx| cx.quit());
            }))
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .id("tabs")
                            .h_full()
                            .min_w_0()
                            .overflow_x_scroll()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(self.render_tab(0, home.into_any_element(), cx))
                            .children(
                                self.tabs
                                    .iter()
                                    .enumerate()
                                    .map(|(index, tab)| self.render_session_tab(index + 1, tab, cx)),
                            ),
                    )
                    .when(!self.tabs.is_empty(), |bar| {
                        bar.child(
                            div()
                                .px_1()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    Button::new("open-manager")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(IconName::Plus))
                                        .tooltip(shortcuts::CONNECTIONS.tip("打开其他连接"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.select(0, window, cx);
                                        })),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(self.active == 0, |button| button.pr_2())
                    .child(theme_button())
                    .child(settings_button(cx)),
            )
            .children(panes)
    }

    fn toggle_vitals(&mut self, cx: &mut Context<Self>) {
        self.layout.update(cx, |layout, cx| layout.toggle_vitals(cx));
    }

    fn toggle_files(&mut self, cx: &mut Context<Self>) {
        self.layout.update(cx, |layout, cx| layout.toggle_files(cx));
    }

    /// Does nothing while the connection manager is in front.
    fn with_session(
        &self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut SessionView, &mut Context<SessionView>),
    ) {
        if let Some(index) = self.active.checked_sub(1) {
            self.tabs[index].view.update(cx, act);
        }
    }
}

/// With a dot while there is a new version to tell about.
fn settings_button(cx: &App) -> impl IntoElement + use<> {
    let news = updates::reminder(cx).map(|release| format!("设置（有新版本 {}）", release.version));
    let has_news = news.is_some();
    div()
        .relative()
        .child(
            Button::new("settings")
                .ghost()
                .small()
                .icon(IconName::Settings)
                .tooltip(shortcuts::SETTINGS.tip(news.as_deref().unwrap_or("设置")))
                .on_click(|_, window, cx| settings_window::open(window, cx)),
        )
        .when(has_news, |button| {
            button.child(
                div().absolute().top(dp(3.)).right(dp(3.)).size(dp(6.)).rounded_full().bg(cx.theme().danger),
            )
        })
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.active.checked_sub(1) {
            Some(index) => self.tabs[index].view.clone().into_any_element(),
            None => self.connections.clone().into_any_element(),
        };
        v_flex()
            .size_full()
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.close_active(window, cx)))
            .on_action(cx.listener(|_, _: &OpenSettings, window, cx| settings_window::open(window, cx)))
            .on_action(cx.listener(|this, _: &ShowConnections, window, cx| this.select(0, window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                this.step(this.tabs.len(), window, cx);
            }))
            .on_action(cx.listener(|this, tab: &SelectTab, window, cx| this.select(tab.0, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleVitals, _, cx| this.toggle_vitals(cx)))
            .on_action(cx.listener(|this, _: &ToggleFiles, _, cx| this.toggle_files(cx)))
            .on_action(cx.listener(|this, _: &ToggleHistory, window, cx| {
                this.with_session(cx, |session, cx| session.toggle_history(window, cx));
            }))
            .on_action(cx.listener(|this, _: &ToggleBar, window, cx| {
                this.with_session(cx, |session, cx| session.toggle_bar(window, cx));
            }))
            .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| {
                this.with_session(cx, |session, cx| session.open_search(window, cx));
            }))
            .on_action(cx.listener(|this, _: &ToggleFullScreen, window, cx| {
                this.layout.update(cx, |layout, cx| layout.toggle_full_screen(window, cx));
            }))
            .on_action(cx.listener(|this, _: &NewConnection, window, cx| {
                if !window.has_active_dialog(cx) {
                    this.select(0, window, cx);
                    this.connections.update(cx, |view, cx| view.edit(None, String::new(), window, cx));
                }
            }))
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_second_tab_of_a_name_gets_a_number() {
        assert_eq!(suffix(free_number(&[])), None);
        assert_eq!(suffix(free_number(&[1])).as_deref(), Some("(2)"));
        // The second was closed.
        assert_eq!(free_number(&[1, 3]), 2);
    }
}
