//! Ending a process from a table: ask, do it, and say how it went.

use gpui_kit::{
    Context, Window,
    component::{WindowExt as _, notification::Notification},
};

use super::{DetailView, Details, Row};
use crate::{
    ssh::{
        self,
        processes::{EndError, ProcessId, Signal},
    },
    ui::{Answer, confirm, notify_error},
};

/// What the user should know before agreeing.
fn consequences(name: &str, signal: Signal, details: Details) -> String {
    let mut text = match signal {
        Signal::Terminate => "会请它自行退出，没保存的内容可能丢失。".to_owned(),
        Signal::Kill => "会立即终止，它来不及保存数据或清理。".to_owned(),
    };
    if details == Details::Network {
        text.push_str("结束的是整个进程，它的其他端口和连接也会一起关闭。");
    }
    // "sshd-session" and the like included.
    if name.starts_with("sshd") {
        text.push_str("这是 SSH 服务的进程，结束后当前连接可能断开，甚至无法再次登录。");
    }
    text
}

impl<R: Row> DetailView<R> {
    pub(super) fn ask_to_end(
        &mut self,
        process: ProcessId,
        signal: Signal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (verb, action) = match signal {
            Signal::Terminate => ("结束", "结束进程"),
            Signal::Kill => ("强制结束", "强制结束"),
        };
        let view = cx.weak_entity();
        confirm(
            format!("{verb}“{}”（PID {}）？", process.name, process.pid),
            consequences(&process.name, signal, R::DETAILS),
            Answer::Destroy(action),
            window,
            cx,
            move |window, cx| {
                // Fails only when the table is gone, and the question with it.
                let _ = view.update(cx, |this, cx| this.end(process.clone(), signal, window, cx));
            },
        );
    }

    fn end(
        &mut self,
        process: ProcessId,
        signal: Signal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pid = process.pid;
        if !self.ending.insert(pid) {
            return;
        }
        cx.notify();
        let (session, name) = (self.session.clone(), process.name.clone());
        // Detached: the answer matters even when the table was closed meanwhile.
        cx.spawn_in(window, async move |this, cx| {
            let result = ssh::run(async move { session.end_process(&process, signal).await }).await;
            // Fails when the table is closed; there is nothing to update then.
            let _ = this.update(cx, |this, cx| {
                this.ending.remove(&pid);
                if matches!(result, Ok(Ok(()) | Err(EndError::Gone))) {
                    this.rows.retain(|row| row.process().is_none_or(|process| process.pid != pid));
                }
                cx.notify();
            });
            // Fails when the window is closed.
            let _ = cx.update(|window, cx| match result {
                Ok(Ok(())) => window.push_notification(
                    Notification::success(format!("已结束“{name}”（PID {pid}）")),
                    cx,
                ),
                Ok(Err(error)) => {
                    notify_error(format!("“{name}”（PID {pid}）：{error}"), window, cx);
                }
                Err(_) => notify_error(format!("结束“{name}”时出错，没有得到结果"), window, cx),
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_what_else_is_lost() {
        let plain = consequences("nginx", Signal::Terminate, Details::Processes);
        assert!(!plain.contains("端口") && !plain.contains("SSH"));
        assert!(consequences("nginx", Signal::Kill, Details::Network).contains("其他端口"));
        assert!(consequences("sshd-session", Signal::Kill, Details::Processes).contains("SSH"));
    }
}
