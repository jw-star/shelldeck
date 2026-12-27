//! All processes, with their user, command line and program.

use std::cmp::Ordering;

use gpui_kit::{Div, Pixels, div, prelude::*, px};
use tokio::sync::mpsc;

use super::{CellText, ColumnKind, Details, Row, Sort, Wording, fixed};
use crate::{
    ssh::{
        ConnectError, Session,
        probe::Update,
        processes::{ProcessDetails, ProcessId},
    },
    ui::format,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Pid,
    User,
    Memory,
    Cpu,
    Name,
    Command,
    Path,
}

impl ColumnKind for Column {
    fn title(self) -> &'static str {
        match self {
            Self::Pid => "PID",
            Self::User => "用户",
            Self::Memory => "内存",
            Self::Cpu => "CPU",
            Self::Name => "名称",
            Self::Command => "命令行",
            Self::Path => "位置",
        }
    }

    fn cell(self) -> Div {
        match self {
            Self::Pid => fixed(60.),
            Self::User => fixed(76.),
            Self::Memory => fixed(62.).text_right(),
            Self::Cpu => fixed(50.).text_right(),
            Self::Name => fixed(120.),
            // Takes what the others leave.
            Self::Command => div().flex_1().min_w_0().truncate(),
            Self::Path => fixed(190.),
        }
    }

    fn starts_descending(self) -> bool {
        matches!(self, Self::Memory | Self::Cpu)
    }
}

#[allow(private_interfaces)]
impl Row for ProcessDetails {
    type Column = Column;
    const DETAILS: Details = Details::Processes;
    const COLUMNS: &'static [Column] = &[
        Column::Pid,
        Column::User,
        Column::Memory,
        Column::Cpu,
        Column::Name,
        Column::Command,
        Column::Path,
    ];
    const FIRST_SORT: Sort<Column> = Sort { by: Column::Cpu, descending: true };
    const MIN_WIDTH: Pixels = px(860.);
    const WORDING: Wording = Wording {
        title: "进程",
        reading: "正在读取进程…",
        unsupported: "这台服务器没有 /proc（不是 Linux），无法查看进程。",
        empty: "没有读到进程",
    };

    async fn watch(session: Session) -> Result<mpsc::Receiver<Update<Self>>, ConnectError> {
        session.watch_processes().await
    }

    fn compare(&self, other: &Self, by: Column) -> Ordering {
        let text = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
        match by {
            Column::Pid => self.process.pid.cmp(&other.process.pid),
            Column::User => text(&self.user, &other.user),
            Column::Memory => self.memory.cmp(&other.memory),
            Column::Cpu => self.cpu.unwrap_or(0.).total_cmp(&other.cpu.unwrap_or(0.)),
            Column::Name => text(&self.process.name, &other.process.name),
            Column::Command => text(&self.command, &other.command),
            Column::Path => text(&self.path, &other.path),
        }
    }

    /// Among idle processes, the large ones are of more interest.
    fn settle(&self, other: &Self) -> Ordering {
        other.memory.cmp(&self.memory).then(self.process.pid.cmp(&other.process.pid))
    }

    fn cell(&self, column: Column) -> CellText {
        match column {
            Column::Pid => CellText::new(self.process.pid.to_string()).quiet(true),
            Column::User => CellText::new(&self.user).quiet(true),
            Column::Memory => CellText::new(format::bytes(self.memory)).quiet(self.memory == 0),
            Column::Cpu => match self.cpu {
                None => CellText::new("…").quiet(true),
                Some(cpu) => CellText::new(format!("{cpu:.1}")).quiet(cpu < 0.05),
            },
            Column::Name => CellText::new(&self.process.name),
            Column::Command => CellText::new(&self.command).quiet(true).long(),
            Column::Path => CellText::new(&self.path).quiet(true).long(),
        }
    }

    fn process(&self) -> Option<&ProcessId> {
        Some(&self.process)
    }

    fn command(&self) -> Option<&str> {
        Some(&self.command)
    }

    fn can_end(&self) -> bool {
        self.process.pid != 1 && !self.command.is_empty()
    }

    fn summary(rows: &[Self]) -> String {
        format!("{} 个进程", rows.len())
    }

    fn note(rows: &[Self]) -> Option<&'static str> {
        // A program that runs but whose path is hidden belongs to someone else.
        let is_hidden = |row: &Self| row.path.is_empty() && !row.command.is_empty();
        rows.iter().any(is_hidden).then_some("位置为空的进程属于其他用户，需要 root 权限才能查看")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, cpu: Option<f32>, memory: u64, command: &str) -> ProcessDetails {
        ProcessDetails {
            process: ProcessId { pid, name: format!("p{pid}") },
            user: "root".into(),
            memory,
            cpu,
            command: command.into(),
            path: String::new(),
        }
    }

    #[test]
    fn the_busiest_come_first_then_the_largest() {
        let rows = vec![
            process(1, Some(0.), 5, "init"),
            process(2, Some(0.), 0, ""),
            process(3, Some(9.), 1, "a"),
            process(4, Some(0.), 70, "b"),
        ];
        let sorted = ProcessDetails::FIRST_SORT.sorted(rows);
        let pids: Vec<u32> = sorted.iter().map(|row| row.process.pid).collect();
        assert_eq!(pids, [3, 4, 1, 2]);
    }

    #[test]
    fn init_and_kernel_threads_cannot_be_ended() {
        assert!(!process(1, None, 5, "/sbin/init").can_end());
        assert!(!process(47, None, 0, "").can_end());
        assert!(process(812, None, 5, "python3").can_end());
    }
}
