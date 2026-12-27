//! Server vitals, read from /proc.

use std::collections::{HashMap, HashSet};

use tokio::sync::mpsc;

use super::{
    client::{ConnectError, Session},
    probe::sections,
};

const PROCESS_LIMIT: usize = 40;

/// awk trims each process to four fields to keep the traffic small.
/// `df` is limited to local disks because a dead network mount would hang it.
const PROBE: &str = r#"
LC_ALL=C; export LC_ALL
while :; do
  echo "@@host"; cat /proc/sys/kernel/hostname; sed -n 's/^PRETTY_NAME=//p' /etc/os-release
  echo "@@page"; getconf PAGESIZE
  echo "@@uptime"; cat /proc/uptime
  echo "@@load"; cat /proc/loadavg
  echo "@@cpu"; grep '^cpu' /proc/stat
  echo "@@memory"; cat /proc/meminfo
  echo "@@network"; cat /proc/net/dev
  echo "@@disk"; df -Plk || df -Pk
  echo "@@process"; cat /proc/[0-9]*/stat | awk '{
    if (!match($0, /.*\)/)) next
    head = substr($0, 1, RLENGTH); split(substr($0, RLENGTH + 2), f, " ")
    print f[12] + f[13], f[22], head }'
  echo "@@end" || exit
  sleep 2
done 2>/dev/null
"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CpuTimes {
    busy: u64,
    total: u64,
}

impl CpuTimes {
    pub(super) fn since(self, before: Self) -> Self {
        Self {
            busy: self.busy.saturating_sub(before.busy),
            total: self.total.saturating_sub(before.total),
        }
    }

    fn percent_of(self, ticks: u64) -> f32 {
        if self.total == 0 { 0. } else { ticks as f32 / self.total as f32 * 100. }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProcessTimes {
    pub(super) name: String,
    ticks: u64,
    pub(super) resident_pages: u64,
}

impl ProcessTimes {
    /// 100 is one full core, as in `top`.
    pub(super) fn cpu_percent(&self, before: Option<&Self>, elapsed: CpuTimes, cores: usize) -> f32 {
        let ticks = before
            // A reused pid is a different process.
            .filter(|earlier| earlier.name == self.name)
            .map_or(0, |earlier| self.ticks.saturating_sub(earlier.ticks));
        elapsed.percent_of(ticks) * cores as f32
    }
}

/// Counters as the server reported them at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    host: String,
    system: String,
    page_size: u64,
    uptime: f64,
    load: [f32; 3],
    cpu: CpuTimes,
    cores: usize,
    memory: Usage,
    swap: Usage,
    received: u64,
    sent: u64,
    disks: Vec<Disk>,
    processes: HashMap<u32, ProcessTimes>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub used: u64,
    pub total: u64,
}

impl Usage {
    pub fn percent(self) -> f32 {
        if self.total == 0 { 0. } else { self.used as f32 / self.total as f32 * 100. }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub mount: String,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    /// 100 is one full core, as in `top`.
    pub cpu: f32,
    pub memory: u64,
}

/// What the sidebar shows: two samples turned into rates.
#[derive(Clone, Debug, PartialEq)]
pub struct Vitals {
    pub host: String,
    pub system: String,
    pub uptime: f64,
    pub load: [f32; 3],
    pub cores: usize,
    pub cpu: f32,
    pub memory: Usage,
    pub swap: Usage,
    /// Bytes per second.
    pub download: f64,
    pub upload: f64,
    pub disks: Vec<Disk>,
    pub processes: Vec<Process>,
}

impl Sample {
    /// `None` when the text has no CPU counters, which means no Linux /proc.
    pub fn parse(text: &str) -> Option<Self> {
        let sections = sections(text);
        let lines = |name: &str| sections.get(name).map(Vec::as_slice).unwrap_or_default();
        let first = |name: &str| lines(name).first().copied().unwrap_or_default();
        let cpu = parse_cpu(first("cpu"))?;
        let (memory, swap) = parse_memory(lines("memory"));
        let (received, sent) = parse_network(lines("network"));
        let mut load = first("load").split_whitespace().map(|value| value.parse().unwrap_or(0.));
        Some(Self {
            host: first("host").to_owned(),
            system: lines("host").get(1).map(|name| name.trim_matches('"').to_owned()).unwrap_or_default(),
            page_size: first("page").trim().parse().unwrap_or(4096),
            uptime: first("uptime").split_whitespace().next()?.parse().ok()?,
            load: std::array::from_fn(|_| load.next().unwrap_or(0.)),
            cpu,
            cores: lines("cpu").len().saturating_sub(1).max(1),
            memory,
            swap,
            received,
            sent,
            disks: parse_disks(lines("disk")),
            processes: lines("process").iter().filter_map(|line| parse_process(line)).collect(),
        })
    }
}

impl Vitals {
    pub fn between(before: &Sample, now: &Sample) -> Self {
        // The server's own clock, so network delay does not distort rates.
        let seconds = now.uptime - before.uptime;
        let rate = |before: u64, now: u64| {
            if seconds > 0. { now.saturating_sub(before) as f64 / seconds } else { 0. }
        };
        let elapsed = now.cpu.since(before.cpu);
        let mut processes: Vec<Process> = now
            .processes
            .iter()
            .map(|(pid, process)| {
                Process {
                    pid: *pid,
                    name: process.name.clone(),
                    cpu: process.cpu_percent(before.processes.get(pid), elapsed, now.cores),
                    memory: process.resident_pages * now.page_size,
                }
            })
            .collect();
        processes.sort_by(|a, b| {
            b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)).then(a.pid.cmp(&b.pid))
        });
        processes.truncate(PROCESS_LIMIT);
        Self {
            host: now.host.clone(),
            system: now.system.clone(),
            uptime: now.uptime,
            load: now.load,
            cores: now.cores,
            cpu: elapsed.percent_of(elapsed.busy).min(100.),
            memory: now.memory,
            swap: now.swap,
            download: rate(before.received, now.received),
            upload: rate(before.sent, now.sent),
            disks: now.disks.clone(),
            processes,
        }
    }
}

pub(super) fn parse_cpu(line: &str) -> Option<CpuTimes> {
    let times: Vec<u64> = line
        .strip_prefix("cpu ")?
        .split_whitespace()
        // guest time is already part of user time
        .take(8)
        .map_while(|value| value.parse().ok())
        .collect();
    let total = times.iter().sum();
    let idle = times.get(3)? + times.get(4).copied().unwrap_or(0);
    Some(CpuTimes { busy: total - idle, total })
}

fn parse_memory(lines: &[&str]) -> (Usage, Usage) {
    let values: HashMap<&str, u64> = lines
        .iter()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name, value.split_whitespace().next()?.parse::<u64>().ok()? * 1024))
        })
        .collect();
    let get = |name: &str| values.get(name).copied();
    let total = get("MemTotal").unwrap_or(0);
    // MemAvailable is missing before Linux 3.14.
    let available = get("MemAvailable").unwrap_or_else(|| {
        ["MemFree", "Buffers", "Cached"].iter().filter_map(|name| get(name)).sum()
    });
    let swap_total = get("SwapTotal").unwrap_or(0);
    (
        Usage { used: total.saturating_sub(available), total },
        Usage { used: swap_total.saturating_sub(get("SwapFree").unwrap_or(0)), total: swap_total },
    )
}

/// Totals over real interfaces. Bridges and container links carry traffic that
/// is counted again on the physical one.
fn parse_network(lines: &[&str]) -> (u64, u64) {
    const VIRTUAL: [&str; 8] = ["lo", "docker", "veth", "br-", "virbr", "cni", "flannel", "cali"];
    lines
        .iter()
        .filter_map(|line| {
            let (name, counters) = line.split_once(':')?;
            if VIRTUAL.iter().any(|prefix| name.trim().starts_with(prefix)) {
                return None;
            }
            let counters: Vec<u64> =
                counters.split_whitespace().map_while(|value| value.parse().ok()).collect();
            Some((*counters.first()?, *counters.get(8)?))
        })
        .fold((0, 0), |sum, counters| (sum.0 + counters.0, sum.1 + counters.1))
}

fn parse_disks(lines: &[&str]) -> Vec<Disk> {
    let mut seen = HashSet::new();
    lines
        .iter()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let device = fields.next()?;
            let is_disk = device.starts_with('/') && !device.starts_with("/dev/loop");
            let total: u64 = fields.next()?.parse().ok()?;
            let used: u64 = fields.next()?.parse().ok()?;
            let mount = fields.skip(2).collect::<Vec<_>>().join(" ");
            // One device mounted in several places is still one disk.
            (is_disk && total > 0 && !mount.is_empty() && seen.insert(device)).then(|| Disk {
                mount,
                usage: Usage { used: used * 1024, total: total * 1024 },
            })
        })
        .collect()
}

/// `ticks pages pid (name)`; the name may hold spaces and parentheses.
pub(super) fn parse_process(line: &str) -> Option<(u32, ProcessTimes)> {
    let mut fields = line.splitn(4, ' ');
    let ticks = fields.next()?.parse::<f64>().ok()? as u64;
    let resident_pages = fields.next()?.parse().ok()?;
    let pid = fields.next()?.parse().ok()?;
    let name = fields.next()?.strip_prefix('(')?.strip_suffix(')')?.to_owned();
    Some((pid, ProcessTimes { name, ticks, resident_pages }))
}

#[derive(Debug)]
pub enum VitalsUpdate {
    Vitals(Box<Vitals>),
    /// Not Linux, or /proc is not readable.
    Unsupported,
    /// Collecting stopped; the numbers on screen are no longer current.
    Stopped,
}

impl Session {
    pub async fn watch_vitals(&self) -> Result<mpsc::Receiver<VitalsUpdate>, ConnectError> {
        let mut samples = self.probe(PROBE).await?;
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let mut previous: Option<Sample> = None;
            loop {
                let text = tokio::select! {
                    text = samples.recv() => text,
                    _ = sender.closed() => return,
                };
                let Some(text) = text else {
                    break;
                };
                let Some(sample) = Sample::parse(&text) else {
                    // The receiver may already be gone.
                    let _ = sender.send(VitalsUpdate::Unsupported).await;
                    return;
                };
                if let Some(before) = &previous {
                    let vitals = Box::new(Vitals::between(before, &sample));
                    if sender.send(VitalsUpdate::Vitals(vitals)).await.is_err() {
                        return;
                    }
                }
                previous = Some(sample);
            }
            let _ = sender.send(VitalsUpdate::Stopped).await;
        });
        Ok(receiver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = "@@host\nweb-01\n\"Debian GNU/Linux 12 (bookworm)\"\n@@page\n4096\n@@uptime\n1000.00 3900.00\n@@load\n0.52 0.40 0.31 2/345 9999\n@@cpu\ncpu  1000 0 500 8000 500 0 0 0 0 0\ncpu0 500 0 250 4000 250 0 0 0 0 0\ncpu1 500 0 250 4000 250 0 0 0 0 0\n@@memory\nMemTotal:        2000 kB\nMemFree:          200 kB\nMemAvailable:    1500 kB\nSwapTotal:       1000 kB\nSwapFree:         750 kB\n@@network\nInter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo: 9999 1 0 0 0 0 0 0 9999 1 0 0 0 0 0 0\n  eth0: 10000 10 0 0 0 0 0 0 5000 10 0 0 0 0 0 0\ndocker0: 777 1 0 0 0 0 0 0 777 1 0 0 0 0 0 0\n@@disk\nFilesystem     1024-blocks    Used Available Capacity Mounted on\n/dev/vda1          41152736 20576368  20576368      50% /\ntmpfs                100000       0    100000       0% /run\n/dev/vda1          41152736 20576368  20576368      50% /var/lib/docker\n/dev/vdb1             1000     900       100      90% /mnt/my data\n@@process\n100 256 1 (systemd)\n50 512 42 (tmux: server (1))\ngarbage\n";

    fn after() -> String {
        BEFORE
            .replace("1000.00 3900.00", "1002.00 3903.00")
            .replace("cpu  1000 0 500 8000 500", "cpu  1100 0 500 8300 500")
            .replace("eth0: 10000", "eth0: 30000")
            .replace("5000 10", "7000 10")
            .replace("50 512 42", "150 512 42")
    }

    #[test]
    fn rates_come_from_two_samples() {
        let vitals = Vitals::between(&Sample::parse(BEFORE).unwrap(), &Sample::parse(&after()).unwrap());
        assert_eq!(vitals.host, "web-01");
        assert_eq!(vitals.system, "Debian GNU/Linux 12 (bookworm)");
        assert_eq!(vitals.cores, 2);
        assert_eq!(vitals.cpu, 25.);
        assert_eq!(vitals.load, [0.52, 0.40, 0.31]);
        assert_eq!(vitals.memory, Usage { used: 500 * 1024, total: 2000 * 1024 });
        assert_eq!(vitals.swap.percent(), 25.);
        assert_eq!((vitals.download, vitals.upload), (10_000., 1_000.));
    }

    #[test]
    fn processes_are_sorted_by_cpu_and_keep_odd_names() {
        let vitals = Vitals::between(&Sample::parse(BEFORE).unwrap(), &Sample::parse(&after()).unwrap());
        assert_eq!(vitals.processes.len(), 2);
        assert_eq!(vitals.processes[0].name, "tmux: server (1)");
        assert_eq!(vitals.processes[0].cpu, 50.);
        assert_eq!(vitals.processes[0].memory, 512 * 4096);
    }

    #[test]
    fn disks_skip_virtual_filesystems_and_repeats() {
        let disks = Sample::parse(BEFORE).unwrap().disks;
        let mounts: Vec<&str> = disks.iter().map(|disk| disk.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/mnt/my data"]);
        assert_eq!(disks[0].usage.percent(), 50.);
    }

    #[test]
    fn a_server_without_proc_is_recognized() {
        assert_eq!(Sample::parse("@@host\n@@cpu\n@@memory\n"), None);
    }

    #[test]
    fn counters_that_went_backwards_do_not_underflow() {
        let vitals = Vitals::between(&Sample::parse(&after()).unwrap(), &Sample::parse(BEFORE).unwrap());
        assert_eq!((vitals.cpu, vitals.download), (0., 0.));
    }
}
