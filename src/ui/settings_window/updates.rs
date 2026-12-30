//! The part about new versions.

use gpui_kit::component::text::TextView;

use super::*;
use crate::updates::{self, Release, Status, Version};

const NOTES_HEIGHT: f32 = 180.;

/// What is new, and where to get it.
pub(super) fn news(release: &Release, cx: &App) -> AnyElement {
    let (page, version) = (release.page(), release.version);
    let buttons = h_flex()
        .gap_2()
        .child(
            Button::new("skip-version")
                .ghost()
                .small()
                .label("跳过这个版本")
                .on_click(move |_, _, cx| updates::skip(version, cx)),
        )
        .child(
            Button::new("get-version")
                .primary()
                .small()
                .label("去下载")
                .on_click(move |_, _, cx| cx.open_url(&page)),
        );
    v_flex()
        .pb_2()
        .child(row(format!("ShellDeck {version}"), Some("下载后替换旧的，连接和设置都会保留".into()), buttons, cx))
        .when(!release.notes.is_empty(), |news| {
            news.child(
                div()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .max_h(dp(NOTES_HEIGHT))
                            .child(
                                div()
                                    .pl_3()
                                    .pr_5()
                                    .py_2()
                                    .text_size(dp(12.5))
                                    .child(TextView::markdown("release-notes", release.notes.clone())),
                            )
                            .overflow_y_scrollbar(),
                    ),
            )
        })
        .into_any_element()
}

pub(super) fn rows(preferences: &Preferences, cx: &App) -> Vec<AnyElement> {
    let status = updates::status(cx);
    let is_checking = *status == Status::Checking;
    let note = match status {
        Status::Idle => None,
        Status::Checking => Some("正在检查…".into()),
        Status::Done if updates::news(cx).is_some() => Some("有新版本，见最上面".into()),
        Status::Done => Some(match updates::skipped(cx) {
            Some(version) => format!("已跳过 {version}，出更新的版本时再提示").into(),
            None => "已经是最新版本".into(),
        }),
        Status::Failed(reason) => Some(reason.clone().into()),
    };
    vec![
        row(
            format!("当前版本 {}", Version::current()),
            note,
            Button::new("check-updates")
                .outline()
                .small()
                .label("立即检查")
                .loading(is_checking)
                .disabled(is_checking)
                .on_click(|_, _, cx| updates::check_now(cx)),
            cx,
        ),
        row(
            "自动检查更新",
            Some("每天向 GitHub 查询一次，只提示，不会自动安装".into()),
            Switch::new("auto-updates")
                .small()
                .checked(preferences.check_updates)
                .accessibility_label("自动检查更新")
                .on_change(|checked: &bool, window, cx| {
                    let check_updates = *checked;
                    change(window, cx, |old| Preferences { check_updates, ..old });
                }),
            cx,
        ),
    ]
}
