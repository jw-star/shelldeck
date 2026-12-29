//! What is shown while the network does not answer.

use std::time::Duration;

use super::*;

const CHECK_INTERVAL: Duration = Duration::from_secs(1);

impl SessionView {
    pub(super) fn watch_silence(&mut self, cx: &mut Context<Self>) {
        self.watch = Some(cx.spawn(async move |this, cx| {
            let mut was_silent = false;
            loop {
                cx.background_executor().timer(CHECK_INTERVAL).await;
                let watched = this.update(cx, |this, cx| {
                    let Phase::Connected(session) = &this.phase else {
                        return false;
                    };
                    let is_silent = session.silence().is_some();
                    // Once more after it is over, to take the note away.
                    if is_silent || was_silent {
                        cx.notify();
                    }
                    was_silent = is_silent;
                    true
                });
                if !matches!(watched, Ok(true)) {
                    return;
                }
            }
        }));
    }

    pub(super) fn render_silence(&self, session: &Session, cx: &mut Context<Self>) -> Option<AnyElement> {
        let seconds = session.silence()?.as_secs();
        let note = h_flex()
            .occlude()
            .absolute()
            .right_4()
            .bottom_12()
            .gap_4()
            .p_3()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().warning)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .shadow_lg()
            .child(
                v_flex()
                    .child(format!("网络没有响应，已等待 {seconds} 秒"))
                    .child(caption("网络恢复后会自动继续。重新连接会打开新的终端。", cx)),
            )
            .child(Button::new("give-up").small().label("重新连接").on_click(cx.listener(
                |this, _, window, cx| {
                    this.terminal.update(cx, |terminal, _| terminal.detach());
                    this.end("已放弃没有响应的连接", window, cx);
                    this.connect(window, cx);
                },
            )));
        Some(note.into_any_element())
    }
}
