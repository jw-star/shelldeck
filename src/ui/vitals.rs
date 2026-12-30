//! The left rail: what the server is doing right now.

use std::{collections::VecDeque, time::Duration};

use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Div, Entity, EventEmitter, FontWeight, Hsla, IntoElement, PathBuilder, Pixels, Render,
    Task, Window, canvas,
    component::{
        ActiveTheme as _, IconName, Sizable as _, button::{Button, ButtonVariants as _}, h_flex, scroll::ScrollableElement as _, tooltip::Tooltip, v_flex,
    },
    div, point, prelude::*, px, relative,
};

use super::{caption, detail::Details, dp, format, layout::Layout};
use crate::ssh::{
    self, Session,
    client::ServerAddress,
    vitals::{Disk, Process, Usage, Vitals, VitalsUpdate},
};

const HISTORY: usize = 60;
pub(super) const COPIED_MARK: Duration = Duration::from_millis(1200);
const WARN_PERCENT: f32 = 75.;
const ALARM_PERCENT: f32 = 90.;
/// Below this the network graph would magnify noise.
const NETWORK_FLOOR: f64 = 16. * 1024.;
const PROCESS_ROWS: usize = 14;
/// Two of these fit side by side unless the rail is made very narrow.
const HEADLINE_MIN_WIDTH: f32 = 88.;
/// A full bar behind a process stands for at least this much, so that an idle
/// server does not look busy.
const CPU_BAR_FLOOR: f32 = 50.;
const MEMORY_BAR_FLOOR_SHARE: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Normal,
    Warn,
    Alarm,
}

impl Level {
    fn of(percent: f32) -> Self {
        if percent >= ALARM_PERCENT {
            Self::Alarm
        } else if percent >= WARN_PERCENT {
            Self::Warn
        } else {
            Self::Normal
        }
    }

    /// `None` while there is nothing to point out.
    fn color(self, cx: &App) -> Option<Hsla> {
        match self {
            Self::Normal => None,
            Self::Warn => Some(cx.theme().warning),
            Self::Alarm => Some(cx.theme().danger),
        }
    }
}

enum State {
    Waiting,
    Live(Box<Vitals>),
    Unsupported,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Cpu,
    Memory,
}

pub enum VitalsEvent {
    /// The network card or the process list was clicked.
    DetailsClicked(Details),
}

pub struct VitalsView {
    layout: Entity<Layout>,
    address: Option<ServerAddress>,
    /// Says so until the task ends.
    address_copied: Option<Task<()>>,
    state: State,
    /// No connection is feeding this view; numbers shown are old.
    stale: bool,
    cpu: VecDeque<f64>,
    download: VecDeque<f64>,
    upload: VecDeque<f64>,
    sort_by: SortBy,
    watch: Option<Task<()>>,
    open_details: Option<Details>,
}

impl EventEmitter<VitalsEvent> for VitalsView {}

fn remember(history: &mut VecDeque<f64>, value: f64) {
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(value);
}

impl VitalsView {
    pub fn new(layout: Entity<Layout>, cx: &mut Context<Self>) -> Self {
        cx.observe(&layout, |_, _, cx| cx.notify()).detach();
        Self {
            layout,
            address: None,
            address_copied: None,
            state: State::Waiting,
            stale: true,
            cpu: VecDeque::new(),
            download: VecDeque::new(),
            upload: VecDeque::new(),
            sort_by: SortBy::Cpu,
            watch: None,
            open_details: None,
        }
    }

    /// Marks the block whose details are on screen.
    pub fn set_open_details(&mut self, details: Option<Details>, cx: &mut Context<Self>) {
        self.open_details = details;
        cx.notify();
    }

    pub fn attach(&mut self, session: Session, cx: &mut Context<Self>) {
        self.address = Some(session.address.clone());
        self.state = State::Waiting;
        self.stale = false;
        self.watch = Some(cx.spawn(async move |this, cx| {
            let updates = ssh::run(async move { session.watch_vitals().await }).await;
            let mut updates = match updates {
                Ok(Ok(updates)) => updates,
                Ok(Err(error)) => {
                    // The tab may be closed already.
                    let _ = this.update(cx, |this, cx| {
                        this.state = State::Failed(error.to_string());
                        cx.notify();
                    });
                    return;
                }
                Err(_) => return,
            };
            while let Some(update) = updates.recv().await {
                if this.update(cx, |this, cx| this.apply(update, cx)).is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Keeps the last numbers on screen, marked as old.
    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.watch = None;
        self.stale = true;
        cx.notify();
    }

    fn apply(&mut self, update: VitalsUpdate, cx: &mut Context<Self>) {
        match update {
            VitalsUpdate::Vitals(vitals) => {
                remember(&mut self.cpu, vitals.cpu.into());
                remember(&mut self.download, vitals.download);
                remember(&mut self.upload, vitals.upload);
                self.state = State::Live(vitals);
            }
            VitalsUpdate::Unsupported => self.state = State::Unsupported,
            VitalsUpdate::Stopped => self.stale = true,
        }
        cx.notify();
    }

    fn render_live(&self, vitals: &Vitals, cx: &Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .gap_2()
            .p_2()
            .when(self.stale, |rail| rail.opacity(0.5))
            .child(self.render_host(vitals, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_stretch()
                    .gap_2()
                    .child(self.render_cpu(vitals, cx))
                    .child(render_memory(vitals, cx)),
            )
            .child(self.render_network(vitals, cx))
            .when(!vitals.disks.is_empty(), |rail| rail.child(render_disks(&vitals.disks, cx)))
            .child(self.render_processes(vitals, cx))
    }

    fn render_host(&self, vitals: &Vitals, cx: &Context<Self>) -> impl IntoElement + use<> {
        let uptime = if self.stale {
            "连接已断开，数据不再更新".to_owned()
        } else {
            format!("已运行 {}", format::uptime(vitals.uptime))
        };
        v_flex()
            .px_1()
            .pb_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(vitals.host.clone()))
            .child(caption(vitals.system.clone(), cx).truncate())
            .child(caption(uptime, cx))
            .children(self.address.as_ref().map(|address| self.render_address(address, cx)))
    }

    fn copy_address(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(address));
        self.address_copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_MARK).await;
            // The tab may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.address_copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_address(
        &self,
        address: &ServerAddress,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let (label, address) = match address {
            ServerAddress::Ip(ip) => ("IP", ip.to_string()),
            ServerAddress::Name(name) => ("域名", name.clone()),
        };
        let theme = cx.theme();
        let is_shown = self.layout.read(cx).show_ip;
        let is_copied = self.address_copied.is_some();
        // The same mask for every address, so its length gives nothing away.
        let text = if is_shown { address.clone() } else { "••••••••".to_owned() };
        h_flex()
            .gap_1()
            .text_size(dp(13.))
            .child(div().flex_none().text_color(theme.muted_foreground).child(label))
            .child(
                div()
                    .id("copy-address")
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .hover(|address| address.text_color(theme.info))
                    .child(text)
                    // Works on a masked address too, without showing it.
                    .tooltip(|window, cx| Tooltip::new("点击复制").build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_address(address.clone(), cx))),
            )
            .child(
                Button::new("toggle-ip")
                    .ghost()
                    .xsmall()
                    .icon(if is_shown { IconName::Eye } else { IconName::EyeOff })
                    .tooltip(if is_shown { "隐藏地址" } else { "显示地址" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.layout.update(cx, |layout, cx| layout.toggle_ip(cx));
                    })),
            )
            .when(is_copied, |row| {
                row.child(caption("已复制", cx).flex_none().text_color(theme.success))
            })
    }

    fn render_cpu(&self, vitals: &Vitals, cx: &Context<Self>) -> impl IntoElement + use<> {
        let level = Level::of(vitals.cpu);
        let [one, five, fifteen] = vitals.load;
        let load = format!("负载 {one:.2}、{five:.2}、{fifteen:.2}（1、5、15 分钟）");
        headline("CPU", vitals.cpu, cx)
            .child(
                graph(vec![(self.cpu.clone(), level.color(cx).unwrap_or(cx.theme().info))], 100.)
                    .h(dp(20.)),
            )
            .child(caption(format!("负载 {one:.2}"), cx).truncate())
            .child(caption(format!("{} 核", vitals.cores), cx))
            .id("cpu-card")
            .tooltip(move |window, cx| Tooltip::new(load.clone()).build(window, cx))
    }

    fn render_network(&self, vitals: &Vitals, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let peak = self
            .download
            .iter()
            .chain(&self.upload)
            .fold(NETWORK_FLOOR, |peak, value| peak.max(*value));
        let reading = |arrow: &str, value: f64, color: Hsla| {
            h_flex()
                .gap_1()
                .child(div().text_color(color).child(arrow.to_owned()))
                .child(div()
                        .text_size(dp(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format::rate(value)))
        };
        card(Level::Normal, cx)
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .child(reading("↓", vitals.download, theme.success))
                    .child(reading("↑", vitals.upload, theme.warning)),
            )
            .child(
                graph(
                    vec![(self.download.clone(), theme.success), (self.upload.clone(), theme.warning)],
                    peak,
                )
                .h(dp(30.)),
            )
            .id("network-card")
            .cursor_pointer()
            .hover(|card| card.border_color(theme.ring))
            .when(self.open_details == Some(Details::Network), |card| card.border_color(theme.ring))
            .tooltip(|window, cx| Tooltip::new("查看端口和连接").build(window, cx))
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(VitalsEvent::DetailsClicked(Details::Network));
            }))
    }

    fn render_processes(&self, vitals: &Vitals, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut processes: Vec<&Process> = vitals.processes.iter().collect();
        if self.sort_by == SortBy::Memory {
            processes.sort_by_key(|process| std::cmp::Reverse(process.memory));
        }
        let heading = |id: &'static str, text: &'static str, sort: SortBy| {
            let active = self.sort_by == sort;
            div()
                .id(id)
                .w(dp(52.))
                .text_right()
                .text_size(dp(12.))
                .cursor_pointer()
                .text_color(if active { cx.theme().foreground } else { cx.theme().muted_foreground })
                .when(active, |heading| heading.font_weight(FontWeight::SEMIBOLD))
                .hover(|style| style.text_color(cx.theme().foreground))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Sorting is not a click on the list around it.
                    cx.stop_propagation();
                    this.sort_by = sort;
                    cx.notify();
                }))
        };
        let sort_by = self.sort_by;
        let floor = match sort_by {
            SortBy::Cpu => CPU_BAR_FLOOR,
            SortBy::Memory => vitals.memory.total as f32 * MEMORY_BAR_FLOOR_SHARE,
        };
        let full = processes.first().map_or(floor, |first| sort_by.value(first).max(floor));
        let number = |text: String, sort: SortBy| {
            div()
                .w(dp(52.))
                .text_right()
                .when(sort != sort_by, |number| number.text_color(cx.theme().muted_foreground))
                .child(text)
        };
        v_flex()
            .id("process-list")
            .px_1()
            .py_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().transparent)
            .cursor_pointer()
            .hover(|list| list.border_color(cx.theme().ring))
            .when(self.open_details == Some(Details::Processes), |list| {
                list.border_color(cx.theme().ring)
            })
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(VitalsEvent::DetailsClicked(Details::Processes));
            }))
            .child(
                h_flex()
                    .pb_1()
                    .mb_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(caption("进程", cx).flex_1())
                    .child(heading("sort-memory", "内存", SortBy::Memory))
                    .child(heading("sort-cpu", "CPU", SortBy::Cpu)),
            )
            .children(processes.into_iter().take(PROCESS_ROWS).map(|process| {
                h_flex()
                    .relative()
                    .h(dp(20.))
                    .text_size(dp(12.))
                    .child(
                        div()
                            .absolute()
                            .left(dp(-4.))
                            .top(px(1.))
                            .bottom(px(1.))
                            .rounded(px(3.))
                            .w(relative(share(sort_by.value(process), full)))
                            .bg(cx.theme().info.opacity(0.16)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(process.name.clone()))
                    .child(number(format::bytes(process.memory), SortBy::Memory))
                    .child(number(format!("{:.1}", process.cpu), SortBy::Cpu))
            }))
    }
}

impl SortBy {
    fn value(self, process: &Process) -> f32 {
        match self {
            Self::Cpu => process.cpu,
            Self::Memory => process.memory as f32,
        }
    }
}

fn share(value: f32, full: f32) -> f32 {
    if full > 0. { (value / full).clamp(0., 1.) } else { 0. }
}

/// Nearly full disks first, the fullest on top. The rest keep their order.
fn by_urgency(disks: &[Disk]) -> Vec<&Disk> {
    let urgency = |disk: &Disk| match Level::of(disk.usage.percent()) {
        Level::Normal => 0.,
        Level::Warn | Level::Alarm => disk.usage.percent(),
    };
    let mut disks: Vec<&Disk> = disks.iter().collect();
    disks.sort_by(|a, b| urgency(b).total_cmp(&urgency(a)));
    disks
}

/// Quiet until its level says otherwise.
fn card(level: Level, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(level.color(cx).unwrap_or(theme.border))
        .bg(theme.popover)
        .when_some(level.color(cx), |card, color| card.bg(theme.popover.blend(color.opacity(0.1))))
}

/// One of the numbers to see first.
fn headline(label: &'static str, percent: f32, cx: &App) -> Div {
    let level = Level::of(percent);
    card(level, cx).flex_1().min_w(dp(HEADLINE_MIN_WIDTH)).gap_0p5().child(caption(label, cx)).child(
        h_flex()
            .items_end()
            .gap_0p5()
            .text_color(level.color(cx).unwrap_or(cx.theme().foreground))
            .child(
                div()
                    .text_size(dp(26.))
                    .line_height(dp(28.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{percent:.0}")),
            )
            .child(div().text_size(dp(12.)).child("%")),
    )
}

fn amount(usage: Usage) -> String {
    format!("{} / {}", format::bytes(usage.used), format::bytes(usage.total))
}

fn render_memory(vitals: &Vitals, cx: &App) -> impl IntoElement + use<> {
    let (memory, swap) = (vitals.memory, vitals.swap);
    let details = if swap.total > 0 {
        format!("内存 {}，交换 {}", amount(memory), amount(swap))
    } else {
        format!("内存 {}", amount(memory))
    };
    headline("内存", memory.percent(), cx)
        .child(h_flex().h(dp(20.)).child(bar(memory.percent(), cx)))
        .child(caption(amount(memory), cx).truncate())
        .when(swap.total > 0, |card| {
            let swap_color = Level::of(swap.percent()).color(cx);
            card.child(
                caption(format!("交换 {:.0}%", swap.percent()), cx)
                    .when_some(swap_color, |swap, color| swap.text_color(color)),
            )
        })
        .id("memory-card")
        .tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
}

fn render_disks(disks: &[Disk], cx: &App) -> impl IntoElement + use<> {
    card(Level::Normal, cx).gap_2().child(caption("磁盘", cx)).children(by_urgency(disks).into_iter().map(
        |disk| {
            let percent = disk.usage.percent();
            let color = Level::of(percent).color(cx);
            v_flex()
                .gap_1()
                .text_size(dp(12.))
                .when_some(color, |row, color| {
                    row.mx(dp(-4.)).p_1().rounded(px(4.)).bg(color.opacity(0.12))
                })
                .child(
                    h_flex()
                        .gap_2()
                        .justify_between()
                        .when_some(color, |line, color| {
                            line.text_color(color).font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(div().min_w_0().truncate().child(disk.mount.clone()))
                        .child(match color {
                            Some(_) => div().flex_none().child(format!("{percent:.0}%")),
                            None => caption(amount(disk.usage), cx).flex_none(),
                        }),
                )
                .child(bar(percent, cx))
                // Only a disk that needs attention takes a third line.
                .when(color.is_some(), |row| {
                    row.child(caption(amount(disk.usage), cx).truncate())
                })
        },
    ))
}

fn bar(percent: f32, cx: &App) -> impl IntoElement + use<> {
    div().h(dp(4.)).w_full().rounded_full().bg(cx.theme().border).child(
        div()
            .h_full()
            .rounded_full()
            .w(relative(share(percent, 100.)))
            .bg(Level::of(percent).color(cx).unwrap_or(cx.theme().info)),
    )
}

/// Filled lines on a shared scale, newest value at the right edge.
fn graph(lines: Vec<(VecDeque<f64>, Hsla)>, peak: f64) -> gpui_kit::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for (values, color) in &lines {
                paint_line(values, *color, peak, bounds, window);
            }
        },
    )
    .w_full()
}

fn paint_line(
    values: &VecDeque<f64>,
    color: Hsla,
    peak: f64,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    if values.len() < 2 {
        return;
    }
    let step = bounds.size.width / (HISTORY - 1) as f32;
    let left = bounds.right() - step * (values.len() - 1) as f32;
    let points: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let height = (value / peak).clamp(0., 1.) as f32;
            point(left + step * index as f32, bounds.bottom() - (bounds.size.height - px(1.)) * height)
        })
        .collect();
    let mut area = PathBuilder::fill();
    area.move_to(point(left, bounds.bottom()));
    points.iter().for_each(|at| area.line_to(*at));
    area.line_to(point(bounds.right(), bounds.bottom()));
    area.close();
    let mut line = PathBuilder::stroke(px(1.25));
    line.move_to(points[0]);
    points[1..].iter().for_each(|at| line.line_to(*at));
    // A path that cannot be built (all points equal) has nothing to show.
    if let Ok(path) = area.build() {
        window.paint_path(path, color.opacity(0.16));
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

impl Render for VitalsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = |text: String| div().p_3().text_sm().text_color(cx.theme().muted_foreground).child(text);
        let content = match &self.state {
            State::Live(vitals) => self.render_live(vitals, cx).into_any_element(),
            State::Waiting if self.stale => note("未连接".into()).into_any_element(),
            State::Waiting => note("正在读取服务器状态…".into()).into_any_element(),
            State::Unsupported => {
                note("这台服务器没有 /proc（不是 Linux），无法显示监控。".into()).into_any_element()
            }
            State::Failed(error) => note(format!("无法读取服务器状态：{error}")).into_any_element(),
        };
        div()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(div().size_full().child(content).overflow_y_scrollbar())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(mount: &str, used: u64) -> Disk {
        Disk { mount: mount.into(), usage: Usage { used, total: 100 } }
    }

    #[test]
    fn nearly_full_disks_come_first_and_the_rest_keep_their_order() {
        let disks = [disk("/", 55), disk("/boot", 60), disk("/data", 80), disk("/log", 97)];
        let mounts: Vec<&str> = by_urgency(&disks).iter().map(|disk| disk.mount.as_str()).collect();
        assert_eq!(mounts, ["/log", "/data", "/", "/boot"]);
    }

    #[test]
    fn levels_start_at_their_thresholds() {
        assert_eq!(Level::of(74.9), Level::Normal);
        assert_eq!(Level::of(75.), Level::Warn);
        assert_eq!(Level::of(90.), Level::Alarm);
    }

    #[test]
    fn a_share_stays_within_the_bar() {
        assert_eq!(share(5., 0.), 0.);
        assert_eq!(share(25., 50.), 0.5);
        assert_eq!(share(400., 100.), 1.);
    }
}
