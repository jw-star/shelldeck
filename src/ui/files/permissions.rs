//! Asks for the permissions of a file or folder.

use gpui_kit::component::{checkbox::Checkbox, dialog::DialogButtonProps};

use super::*;

const WHO: [&str; 3] = ["所有者", "用户组", "其他人"];
const WHAT: [&str; 3] = ["读取", "写入", "执行"];

struct Form {
    mode: u32,
    /// The same in digits.
    digits: Entity<InputState>,
    _typing: Subscription,
}

impl Form {
    fn new(mode: u32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let digits = cx.new(|cx| InputState::new(window, cx).default_value(octal(mode)));
        let typing = cx.subscribe(&digits, |this, digits, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(mode) = parse(&digits.read(cx).value())
            {
                this.mode = mode;
                cx.notify();
            }
        });
        Self { mode, digits, _typing: typing }
    }

    fn set(&mut self, bit: u32, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = if on { self.mode | bit } else { self.mode & !bit };
        let digits = octal(self.mode);
        self.digits.update(cx, |input, cx| input.set_value(digits, window, cx));
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = WHO.into_iter().enumerate().map(|(row, who)| {
            h_flex().gap_4().child(div().w(px(56.)).child(who)).children(
                WHAT.into_iter().enumerate().map(|(column, what)| {
                    let index = row * 3 + column;
                    let bit = 0o400 >> index;
                    Checkbox::new(("permission", index))
                        .label(what)
                        .checked(self.mode & bit != 0)
                        .on_change(cx.listener(move |this, on: &bool, window, cx| {
                            this.set(bit, *on, window, cx);
                        }))
                }),
            )
        });
        v_flex().gap_3().children(rows).child(
            h_flex()
                .gap_4()
                .child(div().w(px(56.)).child("数字"))
                .child(div().w(px(96.)).child(Input::new(&self.digits).small())),
        )
    }
}

impl FilesView {
    pub(super) fn ask_permissions(&mut self, path: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.remote() else {
            return;
        };
        let target = path.clone();
        let mode = ssh::run(async move { files.mode(target).await });
        cx.spawn_in(window, async move |this, cx| {
            // Without an answer the connection is gone; the session view says so.
            let Ok(mode) = mode.await else {
                return;
            };
            // The tab may have been closed.
            let _ = this.update_in(cx, |_, window, cx| match mode {
                Ok(mode) => show_form(path, mode, window, cx),
                Err(error) => notify_error(format!("无法读取权限：{error}"), window, cx),
            });
        })
        .detach();
    }
}

fn show_form(path: RemotePath, mode: u32, window: &mut Window, cx: &mut Context<FilesView>) {
    let form = cx.new(|cx| Form::new(mode, window, cx));
    let view = cx.weak_entity();
    let title = format!("“{}”的权限", file_name(&path).to_string_lossy());
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let (form, view, path) = (form.clone(), view.clone(), path.clone());
        dialog
            .title(title.clone())
            .child(form.clone())
            .button_props(
                DialogButtonProps::default().ok_text("确定").cancel_text("取消").show_cancel(true),
            )
            .on_ok(move |_, window, cx| {
                let Some(mode) = parse(&form.read(cx).digits.read(cx).value()) else {
                    notify_error("权限是 3 或 4 位数字，每位从 0 到 7，例如 755", window, cx);
                    return false;
                };
                let path = path.clone();
                let _ = view.update(cx, |this, cx| {
                    this.change(
                        "无法修改权限",
                        window,
                        cx,
                        |files| async move { files.set_mode(path, mode).await },
                        |_| {},
                    );
                });
                true
            })
    });
}

fn octal(mode: u32) -> String {
    format!("{mode:03o}")
}

fn parse(digits: &str) -> Option<u32> {
    let digits = digits.trim();
    let is_mode = matches!(digits.len(), 3 | 4) && digits.bytes().all(|digit| matches!(digit, b'0'..=b'7'));
    is_mode.then(|| u32::from_str_radix(digits, 8).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_written_like_for_chmod() {
        for (digits, mode) in [("755", 0o755), ("0644", 0o644), ("1777", 0o1777), ("000", 0)] {
            assert_eq!(parse(digits), Some(mode));
        }
        for digits in ["", "7", "75", "789", "+755", "77777", "rwx"] {
            assert_eq!(parse(digits), None, "{digits}");
        }
        assert_eq!((octal(0o44).as_str(), octal(0o4755).as_str()), ("044", "4755"));
    }
}
