//! Uploads and downloads in progress, and what became of them: an icon that
//! blinks while something moves, and a popup with the details.

use std::{path::PathBuf, time::Duration};

use futures::future::{Either, select};
use gpui_kit::{
    Anchor, Animation, AnimationExt as _, AnyElement, App, Context, EventEmitter, FontWeight,
    Hsla, IntoElement, Render, Task, Window,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        popover::Popover,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div, prelude::*, pulsating_between, px, relative,
};
use tokio::sync::watch;

use super::{dp, format, scaled};
use crate::{
    assets,
    preview::check_text,
    shortcuts,
    ssh::{
        self,
        sftp::{FileError, Progress, RemoteFiles, RemotePath, Summary, file_name},
    },
};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const BLINK: Duration = Duration::from_millis(1100);
const POPUP_WIDTH: f32 = 440.;
const MAX_LIST_HEIGHT: f32 = 300.;

#[derive(Clone, Debug)]
pub enum Job {
    Upload { source: PathBuf, folder: RemotePath },
    Download { source: RemotePath, folder: PathBuf },
    /// Downloads a file, then opens it with the system's program for it.
    Open { source: RemotePath, folder: PathBuf },
    /// Downloads a text file for the text editor.
    Edit { source: RemotePath, folder: PathBuf },
}

impl Job {
    fn name(&self) -> String {
        match self {
            Self::Upload { source, .. } => {
                source.file_name().unwrap_or_default().to_string_lossy().into_owned()
            }
            Self::Download { source, .. } | Self::Open { source, .. } | Self::Edit { source, .. } => {
                file_name(source).to_string_lossy().into_owned()
            }
        }
    }

    fn arrow(&self) -> &'static str {
        if matches!(self, Self::Upload { .. }) { "↑" } else { "↓" }
    }
}

pub enum TransferEvent {
    /// Something was uploaded into this folder.
    Uploaded(RemotePath),
    /// A text file is here, to be opened in an editor.
    Copied { source: RemotePath, copy: PathBuf },
}

enum State {
    /// Dropping the task cancels the transfer.
    Running { _task: Task<()> },
    Done { saved: Option<PathBuf>, skipped: usize },
    Failed(String),
}

struct Transfer {
    id: usize,
    job: Job,
    progress: Progress,
    state: State,
}

/// What ended since the popup was last open. The icon shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum News {
    Nothing,
    Done,
    Failed,
}

pub struct Transfers {
    /// Newest first.
    items: Vec<Transfer>,
    next_id: usize,
    is_open: bool,
    news: News,
}

impl EventEmitter<TransferEvent> for Transfers {}

impl Transfers {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self { items: Vec::new(), next_id: 0, is_open: false, news: News::Nothing }
    }

    fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.is_open = open;
        self.news = News::Nothing;
        cx.notify();
    }

    fn report(&mut self, news: News) {
        if !self.is_open {
            // A failure is not covered up by what succeeds after it.
            self.news = self.news.max(news);
        }
    }

    fn running(&self) -> impl Iterator<Item = &Transfer> {
        self.items.iter().filter(|item| matches!(item.state, State::Running { .. }))
    }

    fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.items.retain(|item| matches!(item.state, State::Running { .. }));
        cx.notify();
    }

    pub fn start(&mut self, job: Job, files: RemoteFiles, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let (sender, progress) = watch::channel(Progress::default());
        // Dropping the task drops this receiver, which cancels the transfer.
        let mut finished = ssh::run(run(job.clone(), files, sender));
        let task = cx.spawn(async move |this, cx| {
            let result = loop {
                let tick = cx.background_executor().timer(PROGRESS_INTERVAL);
                match select(finished, Box::pin(tick)).await {
                    Either::Left((result, _)) => break result.unwrap_or(Err(FileError::Cancelled)),
                    Either::Right((_, pending)) => {
                        finished = pending;
                        let now = *progress.borrow();
                        if this.update(cx, |this, cx| this.advance(id, now, cx)).is_err() {
                            return;
                        }
                    }
                }
            };
            let now = *progress.borrow();
            // The tab may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.advance(id, now, cx);
                this.finish(id, result, cx);
            });
        });
        let transfer = Transfer { id, job, progress: Progress::default(), state: State::Running { _task: task } };
        self.items.insert(0, transfer);
        cx.notify();
    }

    fn advance(&mut self, id: usize, progress: Progress, cx: &mut Context<Self>) {
        if let Some(transfer) = self.items.iter_mut().find(|transfer| transfer.id == id)
            && transfer.progress != progress
        {
            transfer.progress = progress;
            cx.notify();
        }
    }

    fn finish(
        &mut self,
        id: usize,
        result: Result<(Option<PathBuf>, Summary), FileError>,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.items.iter().position(|transfer| transfer.id == id) else {
            return;
        };
        let job = self.items[index].job.clone();
        match (result, job) {
            (Ok((saved, summary)), job) => {
                if let (Job::Open { .. }, Some(path)) = (&job, &saved) {
                    cx.open_with_system(path);
                }
                let copy = saved.clone();
                self.items[index].state = State::Done { saved, skipped: summary.skipped };
                self.report(News::Done);
                match job {
                    Job::Upload { folder, .. } => cx.emit(TransferEvent::Uploaded(folder)),
                    Job::Edit { source, .. } if let Some(copy) = copy => {
                        cx.emit(TransferEvent::Copied { source, copy });
                    }
                    _ => {}
                }
            }
            (Err(error), _) => {
                self.items[index].state = State::Failed(error.to_string());
                self.report(News::Failed);
            }
        }
        cx.notify();
    }

    fn remove(&mut self, id: usize, cx: &mut Context<Self>) {
        self.items.retain(|transfer| transfer.id != id);
        cx.notify();
    }

    fn render_transfer(&self, transfer: &Transfer, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = transfer.id;
        let theme = cx.theme();
        let Progress { done, total } = transfer.progress;
        let fraction = fraction(transfer.progress);
        let running = matches!(transfer.state, State::Running { .. });
        let (status, color) = match &transfer.state {
            State::Running { .. } => (
                format!(
                    "{:.0}% · {} / {}",
                    fraction * 100.,
                    format::bytes(done),
                    format::bytes(total)
                ),
                theme.muted_foreground,
            ),
            State::Done { skipped: 0, .. } => {
                (format!("完成 · {}", format::bytes(done)), theme.success)
            }
            State::Done { skipped, .. } => {
                (format!("完成，跳过 {skipped} 个链接或特殊文件"), theme.warning)
            }
            State::Failed(error) => (error.clone(), theme.danger),
        };
        let saved = match &transfer.state {
            State::Done { saved, .. } => saved.clone(),
            _ => None,
        };
        v_flex()
            .flex_none()
            .px_3()
            .py_1p5()
            .gap_1()
            .text_size(dp(12.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(transfer.job.arrow()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(transfer.job.name()))
                    .children(saved.map(|path| {
                        Button::new(("reveal", id)).ghost().xsmall().label(shortcuts::REVEAL_FILE).on_click(
                            move |_, _, cx| cx.reveal_path(&path),
                        )
                    }))
                    .child(
                        Button::new(("remove-transfer", id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(if running { "取消" } else { "移除" })
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
                    ),
            )
            .when(running, |row| {
                row.child(
                    div().w_full().h(dp(4.)).rounded_full().bg(theme.border).child(
                        div().h_full().rounded_full().w(relative(fraction)).bg(theme.info),
                    ),
                )
            })
            .child(div().text_size(dp(12.)).text_color(color).child(status))
    }

    fn render_popup(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let rows: Vec<_> = self.items.iter().map(|item| self.render_transfer(item, cx)).collect();
        let has_finished = self.items.len() > self.running().count();
        let max_height = (window.viewport_size().height - px(140.)).min(scaled(MAX_LIST_HEIGHT, cx));
        v_flex()
            .w(dp(POPUP_WIDTH))
            .child(
                h_flex()
                    .h(dp(34.))
                    .px_3()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("传输记录"))
                    .when(has_finished, |bar| {
                        bar.child(
                            Button::new("clear-transfers")
                                .ghost()
                                .xsmall()
                                .label("清除已结束")
                                .on_click(cx.listener(|this, _, _, cx| this.clear_finished(cx))),
                        )
                    }),
            )
            .map(|popup| match rows.is_empty() {
                true => popup.child(
                    div()
                        .p_4()
                        .text_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("还没有上传或下载"),
                ),
                false => popup.child(
                    v_flex().max_h(max_height).children(rows).overflow_y_scrollbar(),
                ),
            })
            .into_any_element()
    }

    fn render_icon(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let icon = |color: Hsla| Icon::empty().path(assets::TRANSFER).small().text_color(color);
        if self.running().next().is_some() {
            return icon(theme.info)
                .with_animation(
                    "blink",
                    Animation::new(BLINK).repeat().with_easing(pulsating_between(0.2, 1.)),
                    |icon, opacity| icon.opacity(opacity),
                )
                .into_any_element();
        }
        icon(match self.news {
            News::Nothing => theme.foreground,
            News::Done => theme.success,
            News::Failed => theme.danger,
        })
        .into_any_element()
    }

    fn tooltip(&self) -> String {
        let running: Vec<Progress> = self.running().map(|item| item.progress).collect();
        if !running.is_empty() {
            let sum = running.iter().fold(Progress::default(), |sum, next| Progress {
                done: sum.done + next.done,
                total: sum.total + next.total,
            });
            return format!("正在传输 {} 项，{:.0}%", running.len(), fraction(sum) * 100.);
        }
        match self.news {
            News::Nothing => "传输记录".into(),
            News::Done => "传输完成，点击查看".into(),
            News::Failed => "有传输失败，点击查看".into(),
        }
    }
}

fn fraction(progress: Progress) -> f32 {
    if progress.total == 0 { 0. } else { (progress.done as f32 / progress.total as f32).min(1.) }
}

async fn run(
    job: Job,
    files: RemoteFiles,
    progress: watch::Sender<Progress>,
) -> Result<(Option<PathBuf>, Summary), FileError> {
    match job {
        Job::Upload { source, folder } => {
            Ok((None, files.upload(source, folder, progress).await?))
        }
        Job::Download { source, folder } | Job::Open { source, folder } => {
            let (saved, summary) = files.download(source, folder, progress).await?;
            Ok((Some(saved), summary))
        }
        Job::Edit { source, folder } => {
            check_text(&files, source.clone()).await?;
            let (saved, summary) = files.download(source, folder, progress).await?;
            Ok((Some(saved), summary))
        }
    }
}

impl Render for Transfers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (transfers, content) = (cx.entity().downgrade(), cx.entity());
        Popover::new("transfers-popup")
            // Above the button: the file pane is at the bottom of the window.
            .anchor(Anchor::BottomRight)
            .p_0()
            .overflow_hidden()
            .open(self.is_open)
            .on_open_change(move |open, _, cx| {
                // The tab may be closing.
                let _ = transfers.update(cx, |this, cx| this.set_open(*open, cx));
            })
            .trigger(
                Button::new("transfers")
                    .ghost()
                    .small()
                    .tooltip(self.tooltip())
                    .child(self.render_icon(cx)),
            )
            .content(move |_, window, cx| {
                content.update(cx, |this, cx| this.render_popup(window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_outranks_what_succeeds_after_it() {
        assert_eq!(News::Nothing.max(News::Done), News::Done);
        assert_eq!(News::Failed.max(News::Done), News::Failed);
    }

    #[test]
    fn progress_without_a_known_size_is_zero() {
        assert_eq!(fraction(Progress::default()), 0.);
        assert_eq!(fraction(Progress { done: 1, total: 4 }), 0.25);
        assert_eq!(fraction(Progress { done: 9, total: 4 }), 1.);
    }
}
