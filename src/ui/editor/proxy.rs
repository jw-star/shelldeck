//! The proxy page of the connection form.

use gpui_kit::{
    AnyElement, App, Context, Entity, Window,
    component::{
        h_flex,
        input::{Input, InputState},
        radio::{Radio, RadioGroup},
        v_flex,
    },
    prelude::*,
};

use super::{Editor, SecretChange, field, labeled, parse_port};
use crate::{
    ssh::{
        client::Secret,
        proxy::{ProxyKind, ProxyServer},
    },
    ui::dp,
};

/// In the order of the choices on screen.
const KINDS: [Option<ProxyKind>; 3] = [None, Some(ProxyKind::Socks5), Some(ProxyKind::Http)];

pub(super) struct ProxyForm {
    kind: Option<ProxyKind>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
}

impl ProxyForm {
    pub(super) fn new(saved: Option<&ProxyServer>, window: &mut Window, cx: &mut App) -> Self {
        let text = |pick: fn(&ProxyServer) -> String| saved.map(pick).unwrap_or_default();
        let password_hint = if saved.is_some() { "留空则不改动" } else { "可选" };
        let password = field("", password_hint, window, cx);
        password.update(cx, |input, cx| input.set_masked(true, window, cx));
        Self {
            kind: saved.map(|proxy| proxy.kind),
            host: field(text(|proxy| proxy.host.clone()), "127.0.0.1", window, cx),
            port: field(text(|proxy| proxy.port.to_string()), "7890", window, cx),
            user: field(text(|proxy| proxy.user.clone().unwrap_or_default()), "可选", window, cx),
            password,
        }
    }

    pub(super) fn draft(&self, cx: &App) -> ProxyDraft {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        ProxyDraft {
            kind: self.kind,
            host: read(&self.host),
            port: read(&self.port),
            user: read(&self.user),
            // Spaces at either end can be part of a password.
            password: self.password.read(cx).value().to_string(),
        }
    }

    /// Says without a click whether one is used.
    pub(super) fn title(&self) -> &'static str {
        match self.kind {
            None => "代理",
            Some(ProxyKind::Socks5) => "代理（SOCKS5）",
            Some(ProxyKind::Http) => "代理（HTTP）",
        }
    }

    pub(super) fn render(&self, cx: &mut Context<Editor>) -> AnyElement {
        let selected = KINDS.iter().position(|kind| *kind == self.kind);
        let choice = RadioGroup::horizontal("proxy-kind")
            .child(Radio::new("proxy-none").label("不使用"))
            .child(Radio::new("proxy-socks5").label("SOCKS5"))
            .child(Radio::new("proxy-http").label("HTTP"))
            .selected_index(selected)
            .on_change(cx.listener(|this, index: &usize, _, cx| {
                this.proxy.kind = KINDS.get(*index).copied().flatten();
                cx.notify();
            }));
        let row = || h_flex().gap_3().items_start();
        v_flex()
            .gap_3()
            .child(labeled("通过代理连接这台服务器", choice, cx))
            .when(self.kind.is_some(), |form| {
                form.child(
                    row()
                        .child(labeled("地址", Input::new(&self.host), cx).flex_1())
                        .child(labeled("端口", Input::new(&self.port), cx).w(dp(84.))),
                )
                .child(
                    row().child(labeled("用户名", Input::new(&self.user), cx).flex_1()).child(
                        labeled(
                            "密码",
                            Input::new(&self.password).mask_toggle(),
                            cx,
                        )
                        .flex_1(),
                    ),
                )
            })
            .into_any_element()
    }
}

#[derive(Default)]
pub(super) struct ProxyDraft {
    pub kind: Option<ProxyKind>,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
}

pub(super) fn build(
    original: Option<&ProxyServer>,
    draft: ProxyDraft,
) -> Result<(Option<ProxyServer>, SecretChange), &'static str> {
    let Some(kind) = draft.kind else {
        let change = if original.is_some() { SecretChange::Forget } else { SecretChange::Keep };
        return Ok((None, change));
    };
    if draft.host.is_empty() || draft.host.contains(|char: char| char.is_whitespace() || char == '/') {
        return Err("代理地址只填主机名或 IP，例如 127.0.0.1");
    }
    let port = parse_port(&draft.port).ok_or("代理端口应为 1–65535")?;
    if draft.user.is_empty() && !draft.password.is_empty() {
        return Err("填了代理密码，还需要填代理用户名");
    }
    let user = Some(draft.user).filter(|user| !user.is_empty());
    let server = ProxyServer { kind, host: draft.host, port, user };
    let change = if !draft.password.is_empty() {
        SecretChange::Set(Secret::new(draft.password))
    } else if original.is_some_and(|before| *before != server) {
        // The saved password belongs to the old proxy.
        SecretChange::Forget
    } else {
        SecretChange::Keep
    };
    Ok((Some(server), change))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(host: &str, user: &str, password: &str) -> ProxyDraft {
        ProxyDraft {
            kind: Some(ProxyKind::Socks5),
            host: host.into(),
            port: "7890".into(),
            user: user.into(),
            password: password.into(),
        }
    }

    #[test]
    fn a_proxy_password_never_follows_to_another_proxy() {
        let (saved, change) = build(None, draft("a", "me", "pw")).unwrap();
        assert_eq!(change, SecretChange::Set(Secret::new("pw")));
        let edit = |draft| build(saved.as_ref(), draft).unwrap().1;
        assert_eq!(edit(draft("a", "me", "")), SecretChange::Keep);
        assert_eq!(edit(draft("b", "me", "")), SecretChange::Forget);
        assert_eq!(edit(draft("a", "you", "")), SecretChange::Forget);
        assert_eq!(edit(ProxyDraft::default()), SecretChange::Forget);
    }

    #[test]
    fn no_proxy_leaves_the_secret_store_alone() {
        assert_eq!(build(None, ProxyDraft::default()).unwrap(), (None, SecretChange::Keep));
    }

    #[test]
    fn incomplete_proxies_are_refused() {
        assert!(build(None, draft("", "", "")).is_err());
        assert!(build(None, draft("socks5://127.0.0.1", "", "")).is_err());
        assert!(build(None, draft("a", "", "pw")).is_err());
        assert!(build(None, ProxyDraft { port: "0".into(), ..draft("a", "", "") }).is_err());
    }
}
