//! The form behind "new connection" and "edit".

use std::{cell::Cell, path::PathBuf, rc::Rc};

use gpui_kit::{
    App, Context, Entity, FocusHandle, IntoElement, Pixels, Render, Window,
    component::{
        ActiveTheme as _, ElementExt as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        input::{Input, InputState, Textarea, TextareaState},
        radio::{Radio, RadioGroup},
        tab::TabBar,
        v_flex,
    },
    div, prelude::*,
};

use super::{caption, dp, scaled};
use crate::{
    files::home_dir,
    ssh::client::Secret,
    store::{Profile, new_id},
};

mod proxy;

use proxy::{ProxyDraft, ProxyForm};

/// It grows with the text, up to the second.
const NOTE_ROWS: usize = 3;
const MAX_NOTE_ROWS: usize = 8;

/// Hardly anyone needs a proxy, so it is out of the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Login,
    Proxy,
}

/// What is wrong with the form, and where to put it right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Problem {
    page: Page,
    text: &'static str,
}

impl From<&'static str> for Problem {
    fn from(text: &'static str) -> Self {
        Self { page: Page::Login, text }
    }
}

/// What to do with the saved password once the profile is saved.
#[derive(Debug, PartialEq, Eq)]
pub enum SecretChange {
    Keep,
    Set(Secret),
    Forget,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SecretChanges {
    pub login: SecretChange,
    pub proxy: SecretChange,
}

pub struct Editor {
    original: Option<Profile>,
    groups: Vec<String>,
    name: Entity<InputState>,
    group: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    secret: Entity<InputState>,
    key_file: Entity<InputState>,
    uses_key: bool,
    proxy: ProxyForm,
    note: Entity<TextareaState>,
    page: Page,
    /// Of the login page. The other is as high, so that the buttons stay in place.
    page_height: Rc<Cell<Pixels>>,
    /// Keeps the keyboard in the form when a page with the field in use goes.
    focus: FocusHandle,
    error: Option<Problem>,
}

fn field(
    value: impl Into<gpui_kit::SharedString>,
    hint: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value = value.into();
    cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value))
}

impl Editor {
    fn new(
        original: Option<Profile>,
        group: String,
        groups: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved = original.clone();
        let text = |pick: fn(&Profile) -> String| saved.as_ref().map(pick).unwrap_or_default();
        let port = saved.as_ref().map_or(22, |profile| profile.port).to_string();
        let key_file = saved.as_ref().and_then(|profile| profile.key_file.clone());
        let secret_hint =
            if saved.is_some() { "留空则不改动；换主机或用户后需重新输入" } else { "留空则连接时再询问" };
        let secret = field("", secret_hint, window, cx);
        secret.update(cx, |input, cx| input.set_masked(true, window, cx));
        let proxy = ProxyForm::new(saved.as_ref().and_then(|profile| profile.proxy.as_ref()), window, cx);
        let note = text(|profile| profile.note.clone());
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(NOTE_ROWS, MAX_NOTE_ROWS)
                .placeholder("可选，可以写多行，例如用途、负责人、注意事项")
                .default_value(note)
        });
        Self {
            proxy,
            note,
            name: field(text(|profile| profile.name.clone()), "可选，默认用主机名", window, cx),
            group: field(
                saved.as_ref().map_or(group, |profile| profile.group.clone()),
                "可选",
                window,
                cx,
            ),
            host: field(text(|profile| profile.host.clone()), "域名或 IP", window, cx),
            port: field(port, "22", window, cx),
            user: field(
                saved.as_ref().map_or_else(|| "root".to_owned(), |profile| profile.user.clone()),
                "用户名",
                window,
                cx,
            ),
            secret,
            uses_key: key_file.is_some(),
            key_file: field(
                key_file.map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
                "~/.ssh/id_ed25519",
                window,
                cx,
            ),
            original,
            groups,
            page: Page::Login,
            page_height: Rc::default(),
            focus: cx.focus_handle(),
            error: None,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) -> Option<(Profile, SecretChanges)> {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let result = build(
            self.original.as_ref(),
            Draft {
                name: read(&self.name),
                group: read(&self.group),
                host: read(&self.host),
                port: read(&self.port),
                user: read(&self.user),
                key_file: self.uses_key.then(|| read(&self.key_file)),
                // Spaces at either end can be part of a password.
                secret: self.secret.read(cx).value().to_string(),
                proxy: self.proxy.draft(cx),
                note: self.note.read(cx).value().trim().to_owned(),
            },
        );
        self.error = result.as_ref().err().copied();
        if let Some(problem) = self.error {
            self.page = problem.page;
        }
        cx.notify();
        result.ok()
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("选择私钥")
            .set_directory(home_dir().join(".ssh"))
            .pick_file();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(file) = dialog.await {
                let path = file.path().to_string_lossy().into_owned();
                // The form may have been closed behind the panel.
                let _ = this.update_in(cx, |this, window, cx| {
                    this.key_file.update(cx, |input, cx| input.set_value(path, window, cx));
                });
            }
        })
        .detach();
    }
}

struct Draft {
    name: String,
    group: String,
    host: String,
    port: String,
    user: String,
    key_file: Option<String>,
    secret: String,
    proxy: ProxyDraft,
    note: String,
}

fn parse_port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|port| *port != 0)
}

fn build(original: Option<&Profile>, draft: Draft) -> Result<(Profile, SecretChanges), Problem> {
    if draft.host.is_empty() || draft.host.contains(char::is_whitespace) {
        return Err("请填写正确的主机地址".into());
    }
    if draft.user.is_empty() {
        return Err("请填写用户名".into());
    }
    let port = parse_port(&draft.port).ok_or("端口应为 1–65535")?;
    let key_file = match draft.key_file {
        Some(path) if path.is_empty() => return Err("请选择私钥文件".into()),
        Some(path) => Some(match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
            Some(rest) => home_dir().join(rest),
            None => PathBuf::from(path),
        }),
        None => None,
    };
    let saved_proxy = original.and_then(|profile| profile.proxy.as_ref());
    let (proxy, proxy_secret) = proxy::build(saved_proxy, draft.proxy)
        .map_err(|text| Problem { page: Page::Proxy, text })?;
    let profile = Profile {
        id: original.map_or_else(new_id, |profile| profile.id.clone()),
        name: draft.name,
        group: draft.group,
        host: draft.host,
        port,
        user: draft.user,
        key_file,
        proxy,
        note: draft.note,
    };
    let login = if !draft.secret.is_empty() {
        SecretChange::Set(Secret::new(draft.secret))
    } else if original.is_some_and(|before| !before.has_same_login(&profile)) {
        // A saved password belongs to the old account. Sending it to another
        // server would hand it over.
        SecretChange::Forget
    } else {
        SecretChange::Keep
    };
    Ok((profile, SecretChanges { login, proxy: proxy_secret }))
}

fn labeled(label: impl Into<gpui_kit::SharedString>, input: impl IntoElement, cx: &App) -> gpui_kit::Div {
    v_flex().gap_1().child(caption(label, cx)).child(input)
}

impl Editor {
    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn render_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        TabBar::new("editor-pages")
            .underline()
            .selected_index(usize::from(self.page == Page::Proxy))
            .child("基本信息")
            .child(self.proxy.title())
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.show(if *index == 1 { Page::Proxy } else { Page::Login }, window, cx);
            }))
    }

    fn render_auth(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        RadioGroup::horizontal("auth-method")
            .child(Radio::new("auth-password").label("密码"))
            .child(Radio::new("auth-key").label("私钥"))
            .selected_index(Some(usize::from(self.uses_key)))
            .on_change(cx.listener(|this, index: &usize, _, cx| {
                this.uses_key = *index == 1;
                cx.notify();
            }))
    }

    fn render_login(&self, cx: &Context<Self>) -> gpui_kit::Div {
        let row = || h_flex().gap_3().items_start();
        let suggestions: Vec<_> = self
            .groups
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let (group, value) = (self.group.clone(), name.clone());
                Button::new(("group", index)).xsmall().label(name.clone()).on_click(move |_, window, cx| {
                    group.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                })
            })
            .collect();
        v_flex()
            .gap_3()
            .child(
                row()
                    .child(labeled("主机", Input::new(&self.host), cx).flex_1())
                    .child(labeled("端口", Input::new(&self.port), cx).w(dp(84.))),
            )
            .child(
                row().child(labeled("用户名", Input::new(&self.user), cx).flex_1()).child(
                    // As high as the field beside it.
                    labeled("登录方式", h_flex().h(dp(32.)).child(self.render_auth(cx)), cx).flex_1(),
                ),
            )
            .when(self.uses_key, |form| {
                form.child(labeled(
                    "私钥文件",
                    h_flex().gap_2().child(div().flex_1().child(Input::new(&self.key_file))).child(
                        Button::new("browse-key")
                            .label("选择…")
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
                    cx,
                ))
            })
            .child(labeled(
                if self.uses_key { "私钥口令" } else { "密码" },
                Input::new(&self.secret).mask_toggle(),
                cx,
            ))
            .child(
                row()
                    .child(labeled("名称", Input::new(&self.name), cx).flex_1())
                    .child(labeled("分组", Input::new(&self.group), cx).flex_1()),
            )
            .when(!suggestions.is_empty(), |form| {
                form.child(h_flex().flex_wrap().gap_1().children(suggestions))
            })
            .child(labeled("备注", Textarea::new(&self.note), cx))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.page {
            Page::Login => {
                let height = self.page_height.clone();
                self.render_login(cx)
                    .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                    .into_any_element()
            }
            Page::Proxy => div().min_h(self.page_height.get()).child(self.proxy.render(cx)).into_any_element(),
        };
        v_flex()
            .track_focus(&self.focus)
            .gap_4()
            .child(self.render_tabs(cx))
            .child(page)
            .children(
                self.error
                    .map(|problem| div().text_sm().text_color(cx.theme().danger).child(problem.text)),
            )
    }
}

/// Opens the form. `on_save` runs with a valid profile.
pub fn open(
    original: Option<Profile>,
    group: String,
    groups: Vec<String>,
    window: &mut Window,
    cx: &mut App,
    on_save: impl Fn(Profile, SecretChanges, &mut Window, &mut App) + 'static,
) {
    let title = if original.is_some() { "编辑连接" } else { "新建连接" };
    let editor = cx.new(|cx| Editor::new(original, group, groups, window, cx));
    let on_save = Rc::new(on_save);
    let first_build = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first_build.replace(false) {
            let host = editor.read(cx).host.clone();
            host.update(cx, |input, cx| input.focus(window, cx));
        }
        let save = {
            let (editor, on_save) = (editor.clone(), on_save.clone());
            move |window: &mut Window, cx: &mut App| {
                let submitted = editor.update(cx, |editor, cx| editor.submit(cx));
                let Some((profile, secrets)) = submitted else {
                    return false;
                };
                on_save(profile, secrets, window, cx);
                true
            }
        };
        let on_enter = save.clone();
        dialog
            .title(title)
            .w(scaled(460., cx))
            .child(editor.clone())
            .button_props(DialogButtonProps::default().ok_text("保存").cancel_text("取消"))
            .on_ok(move |_, window, cx| on_enter(window, cx))
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-edit")
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("save-connection").primary().label("保存").on_click(
                        move |_, window, cx| {
                            if save(window, cx) {
                                window.close_dialog(cx);
                            }
                        },
                    )),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::proxy::ProxyKind;

    fn draft(host: &str, secret: &str) -> Draft {
        Draft {
            name: "".into(),
            group: "".into(),
            host: host.into(),
            port: "22".into(),
            user: "root".into(),
            key_file: None,
            secret: secret.into(),
            proxy: ProxyDraft::default(),
            note: String::new(),
        }
    }

    #[test]
    fn an_edit_keeps_the_saved_password_for_the_same_login() {
        let (saved, change) = build(None, draft("a", "pw")).unwrap();
        assert_eq!(change.login, SecretChange::Set(Secret::new("pw")));
        let renamed = Draft { name: "new name".into(), ..draft("a", "") };
        let (edited, change) = build(Some(&saved), renamed).unwrap();
        assert_eq!(edited.id, saved.id);
        assert_eq!(change.login, SecretChange::Keep);
    }

    #[test]
    fn a_saved_password_never_follows_to_another_server() {
        let (saved, _) = build(None, draft("a", "pw")).unwrap();
        assert_eq!(build(Some(&saved), draft("b", "")).unwrap().1.login, SecretChange::Forget);
        let other_user = Draft { user: "admin".into(), ..draft("a", "") };
        assert_eq!(build(Some(&saved), other_user).unwrap().1.login, SecretChange::Forget);
    }

    #[test]
    fn a_problem_says_which_page_it_is_on() {
        let page = |draft| build(None, draft).unwrap_err().page;
        assert_eq!(page(draft("", "")), Page::Login);
        let proxy = ProxyDraft { kind: Some(ProxyKind::Http), ..ProxyDraft::default() };
        assert_eq!(page(Draft { proxy, ..draft("a", "") }), Page::Proxy);
    }

    #[test]
    fn incomplete_forms_are_refused() {
        assert!(build(None, draft("", "")).is_err());
        assert!(build(None, Draft { port: "0".into(), ..draft("a", "") }).is_err());
        assert!(build(None, Draft { port: "70000".into(), ..draft("a", "") }).is_err());
        assert!(build(None, Draft { key_file: Some("".into()), ..draft("a", "") }).is_err());
    }
}
