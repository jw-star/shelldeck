//! How a tab says what became of its connection.

use super::*;
use crate::assets;
use gpui_kit::component::{Icon, spinner::Spinner};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Failed,
    Ended,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "正在连接",
            Self::Connected => "已连接",
            Self::Failed => "连接失败",
            Self::Ended => "已断开",
        }
    }

    /// Each has a shape of its own, for those who cannot tell the colors apart.
    pub fn mark(self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let icon = |icon: Icon, color| icon.xsmall().text_color(color).into_any_element();
        match self {
            Self::Connecting => {
                Spinner::new().icon(IconName::LoaderCircle).xsmall().color(theme.warning).into_any_element()
            }
            Self::Connected => div().size(dp(7.)).rounded_full().bg(theme.success).into_any_element(),
            Self::Failed => icon(IconName::CircleX.into(), theme.danger),
            Self::Ended => icon(Icon::empty().path(assets::DISCONNECTED), theme.muted_foreground),
        }
    }
}

impl SessionView {
    pub fn status(&self) -> Status {
        match &self.phase {
            Phase::Connecting | Phase::ConfirmHostKey(_) | Phase::AskSecret { .. } => {
                Status::Connecting
            }
            Phase::Connected(_) => Status::Connected,
            Phase::Failed(_) => Status::Failed,
            Phase::Ended(_) => Status::Ended,
        }
    }

    /// What the tab says under the mouse. A masked address stays masked.
    pub fn summary(&self, cx: &App) -> String {
        let status = self.status().label();
        if self.layout.read(cx).show_ip {
            format!("{} · {status}", self.address())
        } else {
            status.to_owned()
        }
    }

    /// Below the terminal once its shell is gone.
    pub(super) fn render_ended(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Phase::Ended(notice) = &self.phase else {
            return None;
        };
        let banner = h_flex()
            .flex_none()
            .mx_2()
            .mb_2()
            .py_1p5()
            .pl_3()
            .pr_2()
            .gap_2()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().warning)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_sm()
            .child(Icon::empty().path(assets::DISCONNECTED).small().text_color(cx.theme().warning))
            .child(div().flex_1().min_w_0().truncate().child(notice.clone()))
            .child(self.reconnect_button(cx));
        Some(banner.into_any_element())
    }
}
