//! What listens on the server, who is connected, and how much goes through.

use std::cmp::Ordering;

use gpui_kit::{Div, Pixels, div, prelude::*, px};
use tokio::sync::mpsc;

use super::{CellText, ColumnKind, Details, Row, Sort, Wording, fixed};
use crate::{
    ssh::{ConnectError, Session, ports::Port, probe::Update, processes::ProcessId},
    ui::format,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Pid,
    Name,
    Ip,
    Port,
    Peers,
    Connections,
    Upload,
    Download,
}

impl ColumnKind for Column {
    fn title(self) -> &'static str {
        match self {
            Self::Pid => "PID",
            Self::Name => "名称",
            Self::Ip => "监听 IP",
            Self::Port => "端口",
            Self::Peers => "IP 数",
            Self::Connections => "连接数",
            Self::Upload => "上传",
            Self::Download => "下载",
        }
    }

    /// The name takes what the others leave.
    fn cell(self) -> Div {
        match self {
            Self::Pid => fixed(68.),
            Self::Name => div().flex_1().min_w_0().truncate(),
            Self::Ip => fixed(140.).text_right(),
            Self::Port | Self::Peers | Self::Connections => fixed(58.).text_right(),
            Self::Upload | Self::Download => fixed(82.).text_right(),
        }
    }

    fn starts_descending(self) -> bool {
        matches!(self, Self::Peers | Self::Connections | Self::Upload | Self::Download)
    }
}

fn name(port: &Port) -> &str {
    port.process.as_ref().map_or("—", |process| &process.name)
}

fn speed(value: Option<f64>) -> CellText {
    match value {
        // A single sample has no speed yet.
        None => CellText::new("…").quiet(true),
        Some(value) if value < 1. => CellText::new("0").quiet(true),
        Some(value) => CellText::new(format::rate(value)),
    }
}

#[allow(private_interfaces)]
impl Row for Port {
    type Column = Column;
    const DETAILS: Details = Details::Network;
    const COLUMNS: &'static [Column] = &[
        Column::Pid,
        Column::Name,
        Column::Ip,
        Column::Port,
        Column::Peers,
        Column::Connections,
        Column::Upload,
        Column::Download,
    ];
    const FIRST_SORT: Sort<Column> = Sort { by: Column::Port, descending: false };
    const MIN_WIDTH: Pixels = px(730.);
    const WORDING: Wording = Wording {
        title: "网络",
        reading: "正在读取端口和连接…",
        unsupported: "服务器上没有 ss 命令，无法查看端口。它通常在 iproute2 软件包里。",
        empty: "没有监听中的 TCP 端口",
    };

    async fn watch(session: Session) -> Result<mpsc::Receiver<Update<Self>>, ConnectError> {
        session.watch_ports().await
    }

    fn compare(&self, other: &Self, by: Column) -> Ordering {
        let (a, b) = (self, other);
        let pid = |port: &Port| port.process.as_ref().map_or(u32::MAX, |process| process.pid);
        let upload = |port: &Port| port.traffic.unwrap_or_default().upload;
        let download = |port: &Port| port.traffic.unwrap_or_default().download;
        match by {
            Column::Pid => pid(a).cmp(&pid(b)),
            Column::Name => name(a).to_lowercase().cmp(&name(b).to_lowercase()),
            Column::Ip => a.ip.cmp(&b.ip),
            Column::Port => a.port.cmp(&b.port),
            Column::Peers => a.peers.cmp(&b.peers),
            Column::Connections => a.connections.cmp(&b.connections),
            Column::Upload => upload(a).total_cmp(&upload(b)),
            Column::Download => download(a).total_cmp(&download(b)),
        }
    }

    fn settle(&self, other: &Self) -> Ordering {
        self.port.cmp(&other.port).then_with(|| self.ip.cmp(&other.ip))
    }

    fn cell(&self, column: Column) -> CellText {
        match column {
            Column::Pid => {
                let pid = self.process.as_ref().map(|process| process.pid.to_string());
                CellText::new(pid.unwrap_or("—".into())).quiet(true)
            }
            Column::Name => CellText::new(name(self)).quiet(self.process.is_none()),
            Column::Ip => CellText::new(&self.ip).quiet(true),
            Column::Port => CellText::new(self.port.to_string()),
            Column::Peers => CellText::new(self.peers.to_string()).quiet(self.peers == 0),
            Column::Connections => {
                CellText::new(self.connections.to_string()).quiet(self.connections == 0)
            }
            Column::Upload => speed(self.traffic.map(|traffic| traffic.upload)),
            Column::Download => speed(self.traffic.map(|traffic| traffic.download)),
        }
    }

    fn process(&self) -> Option<&ProcessId> {
        self.process.as_ref()
    }

    fn summary(rows: &[Self]) -> String {
        let connections: usize = rows.iter().map(|port| port.connections).sum();
        format!("{} 个监听端口 · {connections} 个连接", rows.len())
    }

    fn note(rows: &[Self]) -> Option<&'static str> {
        rows.iter()
            .any(|port| port.process.is_none())
            .then_some("— 表示查不到进程，可能需要 root 权限")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::ports::Traffic;

    fn port(port: u16, pid: Option<u32>, connections: usize, upload: f64) -> Port {
        Port {
            process: pid.map(|pid| ProcessId { pid, name: format!("p{pid}") }),
            ip: "0.0.0.0".into(),
            port,
            peers: connections,
            connections,
            traffic: Some(Traffic { upload, download: 0. }),
        }
    }

    fn order(sort: Sort<Column>) -> Vec<u16> {
        let ports =
            vec![port(443, Some(5), 0, 0.), port(80, None, 3, 10.), port(22, Some(1), 3, 99.)];
        sort.sorted(ports).iter().map(|port| port.port).collect()
    }

    #[test]
    fn equal_rows_stay_in_port_order_in_both_directions() {
        let by_port = Sort { by: Column::Port, descending: false };
        assert_eq!(order(by_port), [22, 80, 443]);
        let by_connections = by_port.clicked(Column::Connections);
        assert_eq!(order(by_connections), [22, 80, 443]);
        assert_eq!(order(by_connections.clicked(Column::Connections)), [443, 22, 80]);
    }

    #[test]
    fn amounts_start_with_the_largest_and_unknown_processes_go_last() {
        let sort = Sort { by: Column::Port, descending: false };
        assert_eq!(order(sort.clicked(Column::Upload)), [22, 80, 443]);
        assert_eq!(order(sort.clicked(Column::Pid)), [22, 443, 80]);
    }
}
