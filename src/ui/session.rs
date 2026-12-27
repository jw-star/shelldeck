//! One tab: a connection, its terminal, vitals and files, and the questions
//! asked on the way.

use futures::{StreamExt as _, channel::mpsc};
use gpui_kit::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels, SharedString, Subscription, Task,
    Window,
    component::{
        ActiveTheme as _, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState, Search},
        resizable::{h_resizable, resizable_panel, v_resizable},
        v_flex,
    },
    div, prelude::*, px,
};

use super::{
    command_bar::{CommandBar, CommandBarEvent},
    connections::store_secret,
    detail::{DetailView, Details, Row},
    editor::SecretChange,
    files::{FilesEvent, FilesView},
    layout::Layout,
    caption, notify_error,
    search_bar::SearchBar,
    vitals::{VitalsEvent, VitalsView},
};
use crate::{
    files::data_dir,
    folders::FolderStore,
    secrets,
    shortcuts::{self, SECRET_STORE},
    ssh::{
        self, AuthMethod, ConnectError, HostKeyPrompt, Prompt, SecretPrompt, Session, ShellOutput,
        Target,
        client::{Secret, SecretKind},
        hostkeys::HostKeyStore,
        ports::Port,
        processes::ProcessDetails,
        proxy::Proxy,
    },
    store::Profile,
    term::{TerminalEvent, TerminalView},
};

const VITALS_WIDTH: Pixels = px(236.);

pub enum SessionEvent {
    Changed,
}

/// What the tab's dot shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Failed,
    Ended,
}

enum Phase {
    Connecting,
    ConfirmHostKey(HostKeyPrompt),
    AskSecret { prompt: SecretPrompt, input: Entity<InputState>, _enter: Subscription },
    Connected(Session),
    Failed(ConnectError),
    Ended,
}

/// The table that takes the terminal's place while it is open.
struct OpenDetails {
    details: Details,
    view: AnyView,
    focus_handle: FocusHandle,
    _closed: Subscription,
}

pub struct SessionView {
    target: Target,
    /// The saved connection this tab was opened from.
    profile: Option<Profile>,
    hosts: HostKeyStore,
    layout: Entity<Layout>,
    terminal: Entity<TerminalView>,
    vitals: Entity<VitalsView>,
    files: Entity<FilesView>,
    bar: Entity<CommandBar>,
    search: Option<(Entity<SearchBar>, Subscription)>,
    details: Option<OpenDetails>,
    phase: Phase,
    /// Save the secret to the keychain once it has worked.
    remember: bool,
    /// The keychain had a secret for this connection attempt.
    had_saved_secret: bool,
    connecting: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SessionEvent> for SessionView {}

impl Focusable for SessionView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.phase {
            Phase::AskSecret { input, .. } => input.focus_handle(cx),
            _ => match &self.details {
                Some(open) => open.focus_handle.clone(),
                None => self.terminal.focus_handle(cx),
            },
        }
    }
}

impl SessionView {
    pub fn new(
        target: Target,
        profile: Option<Profile>,
        hosts: HostKeyStore,
        layout: Entity<Layout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let terminal = cx.new(TerminalView::new);
        let server = format!("{}@{}:{}", target.user, target.host, target.port);
        let folders = FolderStore::new(data_dir().join("folders.json"), server);
        let files = cx.new(|cx| FilesView::new(folders, window, cx));
        let vitals = cx.new(|cx| VitalsView::new(layout.clone(), cx));
        let bar = cx.new(|cx| CommandBar::new(layout.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&terminal, window, Self::on_terminal_event),
            cx.subscribe_in(&files, window, |this, _, event, window, cx| match event {
                FilesEvent::OpenInTerminal(command) => {
                    this.close_details(cx);
                    if this.enter_command(command, true, window, cx) {
                        this.focus_terminal(window, cx);
                    }
                }
            }),
            cx.subscribe_in(&bar, window, Self::on_bar_event),
            cx.subscribe_in(&vitals, window, |this, _, event, window, cx| match event {
                VitalsEvent::DetailsClicked(details) => this.toggle_details(*details, window, cx),
            }),
            cx.observe(&layout, |_, _, cx| cx.notify()),
            cx.on_release(|this, _| this.disconnect()),
        ];
        let mut this = Self {
            target,
            profile,
            hosts,
            layout,
            terminal,
            vitals,
            files,
            bar,
            search: None,
            details: None,
            phase: Phase::Connecting,
            remember: false,
            had_saved_secret: false,
            connecting: None,
            _subscriptions: subscriptions,
        };
        this.connect(window, cx);
        this
    }

    pub fn title(&self) -> SharedString {
        match &self.profile {
            Some(profile) => profile.title().to_owned().into(),
            None => self.address().into(),
        }
    }

    pub fn status(&self) -> Status {
        match &self.phase {
            Phase::Connecting | Phase::ConfirmHostKey(_) | Phase::AskSecret { .. } => {
                Status::Connecting
            }
            Phase::Connected(_) => Status::Connected,
            Phase::Failed(_) => Status::Failed,
            Phase::Ended => Status::Ended,
        }
    }

    /// Returns whether the terminal took it.
    fn enter_command(
        &mut self,
        command: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let entered =
            self.terminal.update(cx, |terminal, cx| terminal.enter_command(command, run, cx));
        if let Err(reason) = entered {
            notify_error(reason, window, cx);
        }
        entered.is_ok()
    }

    fn focus_terminal(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.terminal.focus_handle(cx), cx);
    }

    fn on_bar_event(
        &mut self,
        _: &Entity<CommandBar>,
        event: &CommandBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The keyboard stays in the bar for the next command.
            CommandBarEvent::Send(command) => {
                if self.enter_command(command, true, window, cx) {
                    self.bar.update(cx, |bar, cx| bar.clear(window, cx));
                }
            }
            CommandBarEvent::Insert(command) => {
                self.enter_command(command, false, window, cx);
                self.focus_terminal(window, cx);
            }
            CommandBarEvent::Run(command) => {
                self.enter_command(command, true, window, cx);
                self.focus_terminal(window, cx);
            }
            CommandBarEvent::FocusTerminal => self.focus_terminal(window, cx),
            CommandBarEvent::ToggleSearch => match self.search {
                Some(_) => self.close_search(window, cx),
                None => self.open_search(window, cx),
            },
        }
    }

    /// Switches to another table, or closes the one that is open already.
    fn toggle_details(&mut self, details: Details, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.as_ref().is_some_and(|open| open.details == details) {
            self.close_details(cx);
            self.focus_terminal(window, cx);
            return;
        }
        let Phase::Connected(session) = &self.phase else {
            return;
        };
        let session = session.clone();
        match details {
            Details::Network => self.open_details::<Port>(session, window, cx),
            Details::Processes => self.open_details::<ProcessDetails>(session, window, cx),
        }
    }

    fn open_details<R: Row>(
        &mut self,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| DetailView::<R>::new(session, cx));
        let closed = cx.subscribe_in(&view, window, |this, _, _, window, cx| {
            this.close_details(cx);
            this.focus_terminal(window, cx);
        });
        let focus_handle = view.focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.details = Some(OpenDetails {
            details: R::DETAILS,
            view: view.into(),
            focus_handle,
            _closed: closed,
        });
        self.vitals.update(cx, |vitals, cx| vitals.set_open_details(Some(R::DETAILS), cx));
        cx.notify();
    }

    /// Brings the terminal back. Call before anything that acts on it.
    fn close_details(&mut self, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            self.vitals.update(cx, |vitals, cx| vitals.set_open_details(None, cx));
            cx.notify();
        }
    }

    /// Opens the history popup. It hangs on the bar, so that has to be there.
    pub fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_details(cx);
        if !self.layout.read(cx).show_bar {
            self.layout.update(cx, |layout, cx| layout.toggle_bar(cx));
        }
        self.bar.update(cx, |bar, cx| bar.toggle_history(window, cx));
    }

    pub fn toggle_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_details(cx);
        if self.layout.read(cx).show_bar {
            self.focus_terminal(window, cx);
        }
        self.layout.update(cx, |layout, cx| layout.toggle_bar(cx));
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_details(cx);
        if self.search.is_none() {
            let search = cx.new(|cx| SearchBar::new(self.terminal.clone(), window, cx));
            let closed =
                cx.subscribe_in(&search, window, |this, _, _, window, cx| this.close_search(window, cx));
            self.search = Some((search, closed));
            self.bar.update(cx, |bar, _| bar.is_searching = true);
        }
        if let Some((search, _)) = &self.search {
            window.focus(&search.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        self.bar.update(cx, |bar, _| bar.is_searching = false);
        self.terminal.update(cx, |terminal, cx| terminal.search("", cx));
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn disconnect(&self) {
        if let Phase::Connected(session) = &self.phase {
            let session = session.clone();
            ssh::runtime().spawn(async move { session.disconnect().await });
        }
    }

    fn address(&self) -> String {
        format!("{}@{}", self.target.user, self.target.host)
    }

    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_phase(Phase::Connecting, cx);
        self.remember = false;
        let (target, hosts) = (self.target.clone(), self.hosts.clone());
        let saved = self.profile.as_ref().map(|profile| profile.id.clone());
        self.connecting = Some(cx.spawn_in(window, async move |this, cx| {
            let proxy_user = target.proxy.as_ref().and_then(|proxy| proxy.server.user.as_ref());
            let proxy_secret = saved.clone().filter(|_| proxy_user.is_some());
            let secret = match saved {
                Some(id) => match load_secret(id).await {
                    Ok(secret) => secret,
                    Err(message) => {
                        // Not fatal: the user is asked for it instead.
                        let shown = this.update_in(cx, |_, window, cx| notify_error(message, window, cx));
                        if shown.is_err() {
                            return;
                        }
                        None
                    }
                },
                None => None,
            };
            let had_saved = secret.is_some();
            if this.update(cx, |this, _| this.had_saved_secret = had_saved).is_err() {
                return;
            }
            let (prompts, mut questions) = mpsc::unbounded();
            let proxy_password = match proxy_secret {
                Some(id) => match load_secret(secrets::proxy_id(&id)).await {
                    Ok(password) => password,
                    Err(message) => {
                        // Without it the proxy says no, and there is nothing to ask.
                        if this.update_in(cx, |_, window, cx| notify_error(message, window, cx)).is_err() {
                            return;
                        }
                        None
                    }
                },
                None => None,
            };
            let proxy = target.proxy.map(|proxy| Proxy { password: proxy_password, ..proxy });
            let target = Target { secret, proxy, ..target };
            let connected = ssh::run(ssh::client::connect(target, hosts, prompts));
            // The question channel closes once connecting is over.
            while let Some(prompt) = questions.next().await {
                if this.update_in(cx, |this, window, cx| this.show_prompt(prompt, window, cx)).is_err() {
                    return;
                }
            }
            let session = match connected.await.unwrap_or(Err(ConnectError::Cancelled)) {
                Ok(session) => session,
                Err(error) => {
                    // The tab may have been closed meanwhile.
                    let _ = this.update(cx, |this, cx| this.set_phase(Phase::Failed(error), cx));
                    return;
                }
            };
            let Ok(size) = this.read_with(cx, |this, cx| this.terminal.read(cx).size()) else {
                return;
            };
            let shell = ssh::run({
                let session = session.clone();
                async move { session.open_shell(size).await }
            });
            let shell = shell.await.unwrap_or(Err(ConnectError::Cancelled));
            let _ = this.update_in(cx, |this, window, cx| match shell {
                Ok((input, output)) => {
                    this.terminal.update(cx, |terminal, cx| terminal.attach(input, output, cx));
                    this.on_connected(session, window, cx);
                }
                Err(error) => this.set_phase(Phase::Failed(error), cx),
            });
        }));
    }

    fn on_connected(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.vitals.update(cx, |vitals, cx| vitals.attach(session.clone(), cx));
        self.files.update(cx, |files, cx| files.attach(session.clone(), window, cx));
        self.bar.update(cx, |bar, cx| bar.attach(session.clone(), cx));
        if self.remember
            && let (Some(profile), Some(secret)) = (&self.profile, &session.secret)
        {
            store_secret(profile.id.clone(), SecretChange::Set(secret.clone()), window, cx);
        }
        let had_focus = self.is_focused(window, cx);
        self.set_phase(Phase::Connected(session), cx);
        // Do not pull the keyboard away from another tab.
        if had_focus {
            window.focus(&self.terminal.focus_handle(cx), cx);
        }
    }

    fn is_focused(&self, window: &Window, cx: &App) -> bool {
        window.focused(cx).is_none_or(|focused| {
            focused == self.focus_handle(cx) || focused == self.terminal.focus_handle(cx)
        })
    }

    fn set_phase(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.emit(SessionEvent::Changed);
        cx.notify();
    }

    fn show_prompt(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        match prompt {
            Prompt::HostKey(prompt) => self.set_phase(Phase::ConfirmHostKey(prompt), cx),
            Prompt::Secret(prompt) => {
                // The saved one no longer works, so offer to replace it.
                self.remember |= std::mem::take(&mut self.had_saved_secret);
                let input = cx.new(|cx| InputState::new(window, cx).masked(true));
                let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.answer_secret(window, cx);
                    }
                });
                if self.is_focused(window, cx) {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
                self.set_phase(Phase::AskSecret { prompt, input, _enter: enter }, cx);
            }
        }
    }

    fn answer_host_key(&mut self, trust: bool, cx: &mut Context<Self>) {
        if let Phase::ConfirmHostKey(prompt) = std::mem::replace(&mut self.phase, Phase::Connecting) {
            // If the connection died while we asked, its error arrives next.
            let _ = prompt.reply.send(trust);
        }
        cx.notify();
    }

    fn answer_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The field is about to go away.
        window.focus(&self.terminal.focus_handle(cx), cx);
        if let Phase::AskSecret { prompt, input, .. } =
            std::mem::replace(&mut self.phase, Phase::Connecting)
        {
            let _ = prompt.reply.send(Secret::new(input.read(cx).value().to_string()));
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        // Dropping the task drops the connection attempt with it.
        self.connecting = None;
        self.set_phase(Phase::Failed(ConnectError::Cancelled), cx);
    }

    fn forget_host_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.hosts.forget(&self.target.host, self.target.port) {
            // The new key still has to be confirmed like a first contact.
            Ok(()) => self.connect(window, cx),
            Err(error) => notify_error(format!("无法删除旧的指纹记录：{error}"), window, cx),
        }
    }

    fn on_terminal_event(
        &mut self,
        _: &Entity<TerminalView>,
        event: &TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Tabs keep the name the user chose.
            TerminalEvent::TitleChanged(_) => {}
            TerminalEvent::CommandRun(command) => {
                self.bar.update(cx, |bar, cx| bar.remember(command.clone(), cx));
            }
            TerminalEvent::Ended(end) => {
                let notice = match end {
                    ShellOutput::Exited { status: Some(status) } => format!("会话已结束（退出码 {status}）"),
                    ShellOutput::Exited { status: None } => "会话已被信号终止".to_owned(),
                    _ => "连接已断开".to_owned(),
                };
                self.terminal.update(cx, |terminal, cx| terminal.print_notice(&notice, cx));
                self.disconnect();
                // The offer to reconnect is in the terminal.
                if self.details.is_some() {
                    let had_focus = self.is_focused(window, cx);
                    self.close_details(cx);
                    if had_focus {
                        self.focus_terminal(window, cx);
                    }
                }
                self.vitals.update(cx, |vitals, cx| vitals.detach(cx));
                self.files.update(cx, |files, cx| files.detach(cx));
                self.bar.update(cx, |bar, cx| bar.detach(cx));
                self.set_phase(Phase::Ended, cx);
            }
        }
    }

    fn render_overlay(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let card = v_flex()
            .w(px(460.))
            .gap_3()
            .p_5()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .shadow_lg();
        let heading = |text: String| div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(text);
        let mono = |text: String| div().font_family(cx.theme().mono_font_family.clone()).text_size(px(12.)).child(text);
        let cancel = |cx: &mut Context<Self>| {
            Button::new("cancel")
                .label("取消")
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        };
        let card = match &self.phase {
            Phase::Connected(_) => return None,
            Phase::Connecting => card
                .child(heading(format!("正在连接 {}…", self.address())))
                .child(h_flex().justify_end().child(cancel(cx))),
            Phase::ConfirmHostKey(prompt) => card
                .child(heading("首次连接，请确认主机指纹".into()))
                .child(format!("{}:{} 使用 {} 密钥：", prompt.host, prompt.port, prompt.algorithm))
                .child(mono(prompt.fingerprint.clone()))
                .child(caption("请与服务器管理员提供的指纹核对。确认后会记住它，以后变化时会拦截。", cx))
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(Button::new("reject-key").label("取消").on_click(cx.listener(|this, _, _, cx| {
                            this.answer_host_key(false, cx);
                        })))
                        .child(Button::new("trust-key").primary().label("信任并连接").on_click(cx.listener(
                            |this, _, _, cx| this.answer_host_key(true, cx),
                        ))),
                ),
            Phase::AskSecret { prompt, input, .. } => card
                .child(heading(match prompt.kind {
                    SecretKind::Password => format!("{} 的密码", self.address()),
                    SecretKind::Passphrase => "私钥口令".into(),
                }))
                .when(prompt.retry, |card| {
                    card.child(div().text_color(cx.theme().danger).child("验证失败，请重新输入"))
                })
                .child(Input::new(input))
                .when(self.profile.is_some(), |card| {
                    card.child(
                        Checkbox::new("remember-secret")
                            .label(format!("记住，保存到{SECRET_STORE}"))
                            .checked(self.remember)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.remember = *checked;
                                cx.notify();
                            })),
                    )
                })
                .child(h_flex().gap_2().justify_end().child(cancel(cx)).child(
                    Button::new("submit-secret").primary().label("连接").on_click(cx.listener(
                        |this, _, window, cx| this.answer_secret(window, cx),
                    )),
                )),
            Phase::Failed(ConnectError::HostKeyChanged { host, port, known, offered }) => card
                .border_color(cx.theme().danger)
                .child(heading("主机指纹已变化，连接已拦截".into()).text_color(cx.theme().danger))
                .child(format!(
                    "{host}:{port} 出示的密钥与上次确认的不同。可能是服务器重装过，也可能有人在冒充它。\
                     没有发送任何密码。"
                ))
                .child(v_flex().gap_1().child(caption("记录的指纹", cx)).child(mono(known.join("\n"))))
                .child(v_flex().gap_1().child(caption("这次收到的指纹", cx)).child(mono(offered.clone())))
                .child(caption("只有向管理员核实过新指纹后，才应删除旧记录。删除后会重新请你确认。", cx))
                .child(
                    h_flex().justify_end().child(
                        Button::new("forget-key")
                            .danger()
                            .label("已核实，删除旧记录并重新连接")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.forget_host_key(window, cx);
                            })),
                    ),
                ),
            Phase::Failed(error) => card
                .child(heading("连接失败".into()))
                .child(error.to_string())
                .child(self.reconnect_button(cx)),
            Phase::Ended => return Some(
                div().absolute().right_4().bottom_12().child(self.reconnect_button(cx)).into_any_element(),
            ),
        };
        // Without this, clicks would also reach the terminal and take the focus.
        Some(div().occlude().absolute().inset_0().flex().items_center().justify_center().child(card).into_any_element())
    }

    fn reconnect_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().justify_end().child(
            Button::new("reconnect")
                .primary()
                .label("重新连接")
                .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
        )
    }
}

impl Render for SessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.render_overlay(cx);
        let show_bar = self.layout.read(cx).show_bar;
        let screen = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.terminal.clone())
            .children(self.search.as_ref().map(|(search, _)| {
                div().absolute().top_2().right_3().child(search.clone())
            }))
            .when(!show_bar, |screen| {
                screen.child(
                    div().occlude().absolute().right_3().bottom_2().child(
                        Button::new("show-bar")
                            .outline()
                            .xsmall()
                            .icon(IconName::ChevronUp)
                            .tooltip(shortcuts::BAR.tip("显示底栏"))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_bar(window, cx))),
                    ),
                )
            })
            .children(overlay);
        let details = self.details.as_ref().map(|open| open.view.clone());
        let terminal = v_flex()
            .size_full()
            // A text field takes the search shortcut for itself.
            .on_action(cx.listener(|this, _: &Search, window, cx| this.open_search(window, cx)))
            .map(|center| match details {
                Some(details) => center.child(details),
                None => center
                    .child(screen)
                    .when(show_bar, |center| center.child(self.bar.clone())),
            });
        let layout = self.layout.read(cx);
        h_resizable("session-columns")
            .with_state(&layout.columns)
            .child(
                resizable_panel()
                    .size(VITALS_WIDTH)
                    .size_range(px(180.)..px(380.))
                    .fixed()
                    .visible(layout.show_vitals)
                    .child(self.vitals.clone()),
            )
            .child(
                resizable_panel().child(
                    v_resizable("session-rows")
                        .with_state(&layout.rows)
                        .child(resizable_panel().size_range(px(160.)..Pixels::MAX).child(terminal))
                        .child(
                            resizable_panel()
                                .size(px(250.))
                                .size_range(px(110.)..Pixels::MAX)
                                .fixed()
                                .visible(layout.show_files)
                                .child(self.files.clone()),
                        ),
                ),
            )
    }
}

/// The keychain may show a system prompt, so it must not block the main thread.
async fn load_secret(id: String) -> Result<Option<Secret>, String> {
    let loaded = ssh::run(async move { tokio::task::spawn_blocking(move || secrets::load(&id)).await });
    match loaded.await {
        Ok(Ok(Ok(secret))) => Ok(secret),
        Ok(Ok(Err(error))) => Err(format!("无法读取{SECRET_STORE}：{error}")),
        _ => Err(format!("无法读取{SECRET_STORE}")),
    }
}

/// Parses `[user@]host[:port]`, with IPv6 hosts in brackets.
pub fn parse_address(text: &str) -> Option<Target> {
    let (user, rest) = match text.trim().rsplit_once('@') {
        Some((user, rest)) => (user.to_owned(), rest),
        // The second is what Windows calls it.
        None => (std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok()?, text.trim()),
    };
    let (host, port) = if let Some(rest) = rest.strip_prefix('[') {
        let (host, port) = rest.split_once(']')?;
        (host, port.strip_prefix(':'))
    } else if rest.matches(':').count() == 1 {
        let (host, port) = rest.split_once(':')?;
        (host, Some(port))
    } else {
        (rest, None)
    };
    let port = match port {
        Some(port) => port.parse().ok().filter(|port| *port != 0)?,
        None => 22,
    };
    let is_valid = !user.is_empty() && !host.is_empty() && !host.contains(char::is_whitespace);
    is_valid.then(|| Target { host: host.to_owned(), port, user, auth: AuthMethod::Password, secret: None, proxy: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Option<(String, String, u16)> {
        parse_address(text).map(|target| (target.user, target.host, target.port))
    }

    #[test]
    fn addresses_take_user_host_and_port() {
        assert_eq!(parts("root@web:2222"), Some(("root".into(), "web".into(), 2222)));
        assert_eq!(parts("root@10.0.0.1"), Some(("root".into(), "10.0.0.1".into(), 22)));
        assert_eq!(parts("a@[::1]:2200"), Some(("a".into(), "::1".into(), 2200)));
        assert_eq!(parts("a@fe80::1"), Some(("a".into(), "fe80::1".into(), 22)));
    }

    #[test]
    fn broken_addresses_are_rejected() {
        for text in ["@host", "a@", "a@host:0", "a@host:99999", "a@ho st"] {
            assert_eq!(parts(text), None, "{text}");
        }
    }
}
