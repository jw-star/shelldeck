//! Every process in detail, read from /proc, and ending one.

use std::{collections::HashMap, fmt, time::Duration};

use tokio::sync::mpsc;

use super::{
    client::{ConnectError, Session},
    probe::{Update, sections},
    vitals::{CpuTimes, ProcessTimes, parse_cpu, parse_process},
};

/// One pass of a few commands over all processes: starting something for each
/// of them would show up in the very numbers we read. `head` names each file
/// and keeps huge command lines short; `sed` keeps them from posing as ours.
const PROBE: &str = r#"
LC_ALL=C; export LC_ALL
while :; do
  echo "@@page"; getconf PAGESIZE
  echo "@@cpu"; grep '^cpu' /proc/stat
  echo "@@users"; cut -d: -f1,3 /etc/passwd
  echo "@@process"; cat /proc/[0-9]*/stat | awk '{
    if (!match($0, /.*\)/)) next
    head = substr($0, 1, RLENGTH); split(substr($0, RLENGTH + 2), f, " ")
    print f[12] + f[13], f[22], head }'
  echo "@@owner"; grep '^Uid:' /proc/[0-9]*/status
  echo "@@path"; ls -l /proc/[0-9]*/exe
  echo "@@command"; head -c 1024 /proc/[0-9]*/cmdline | tr '\0' ' ' | sed 's/^@@/ @@/'
  echo; echo "@@end" || exit
  sleep 2
done 2>/dev/null
"#;

const END_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessId {
    pub pid: u32,
    /// As the kernel has it: at most 15 bytes.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessDetails {
    pub process: ProcessId,
    pub user: String,
    pub memory: u64,
    /// 100 is one full core. Unknown until there are two samples to compare.
    pub cpu: Option<f32>,
    /// Empty for kernel threads.
    pub command: String,
    /// Empty for kernel threads, and for the processes of others without root.
    pub path: String,
}

struct Sample {
    page_size: u64,
    cpu: CpuTimes,
    cores: usize,
    processes: HashMap<u32, ProcessTimes>,
    users: HashMap<u32, String>,
    commands: HashMap<u32, String>,
    paths: HashMap<u32, String>,
}

/// The pid in `/proc/12/exe`, and what follows it.
fn split_pid(text: &str) -> Option<(u32, &str)> {
    let start = text.find("/proc/")? + "/proc/".len();
    let (pid, rest) = text[start..].split_once('/')?;
    Some((pid.parse().ok()?, rest))
}

impl Sample {
    fn parse(text: &str) -> Option<Self> {
        let sections = sections(text);
        let lines = |name: &str| sections.get(name).map(Vec::as_slice).unwrap_or_default();
        let names: HashMap<&str, &str> = lines("users")
            .iter()
            .filter_map(|line| line.rsplit_once(':').map(|(name, id)| (id, name)))
            .collect();
        // "/proc/12/status:Uid:  real  effective  saved  filesystem"
        let users = lines("owner").iter().filter_map(|line| {
            let (pid, rest) = split_pid(line)?;
            let id = rest.split_whitespace().nth(2)?;
            Some((pid, names.get(id).copied().unwrap_or(id).to_owned()))
        });
        let paths = lines("path").iter().filter_map(|line| {
            let (pid, rest) = split_pid(line)?;
            Some((pid, rest.split_once(" -> ")?.1.to_owned()))
        });
        Some(Self {
            page_size: lines("page").first().and_then(|size| size.trim().parse().ok()).unwrap_or(4096),
            cpu: parse_cpu(lines("cpu").first()?)?,
            cores: lines("cpu").len().saturating_sub(1).max(1),
            processes: lines("process").iter().filter_map(|line| parse_process(line)).collect(),
            users: users.collect(),
            commands: parse_commands(lines("command")),
            paths: paths.collect(),
        })
    }

    fn rows(&self, before: Option<&Self>) -> Vec<ProcessDetails> {
        let text = |map: &HashMap<u32, String>, pid| map.get(pid).cloned().unwrap_or_default();
        self.processes
            .iter()
            .map(|(pid, process)| ProcessDetails {
                process: ProcessId { pid: *pid, name: process.name.clone() },
                user: text(&self.users, pid),
                memory: process.resident_pages * self.page_size,
                cpu: before.map(|before| {
                    let elapsed = self.cpu.since(before.cpu);
                    process.cpu_percent(before.processes.get(pid), elapsed, self.cores)
                }),
                command: text(&self.commands, pid),
                path: text(&self.paths, pid),
            })
            .collect()
    }
}

/// `==> /proc/12/cmdline <==`, then the arguments, then an empty line.
fn parse_commands(lines: &[&str]) -> HashMap<u32, String> {
    let mut commands: HashMap<u32, String> = HashMap::new();
    let mut current = None;
    for line in lines {
        if let Some(header) = line.strip_prefix("==> ").and_then(|line| line.strip_suffix(" <==")) {
            current = split_pid(header).map(|(pid, _)| pid);
        } else if let Some(pid) = current {
            let text: String =
                line.trim().chars().map(|char| if char.is_control() { ' ' } else { char }).collect();
            if !text.is_empty() {
                let command = commands.entry(pid).or_default();
                if !command.is_empty() {
                    command.push(' ');
                }
                command.push_str(&text);
            }
        }
    }
    commands
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Asks the process to clean up and leave.
    Terminate,
    /// Gives it no say.
    Kill,
}

#[derive(Debug)]
pub enum EndError {
    /// It ended on its own, or its pid is another process by now.
    Gone,
    /// The signal was sent, and the process is still there.
    StillRunning,
    Refused(String),
    Connection(ConnectError),
}

impl fmt::Display for EndError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => write!(f, "这个进程已经不在了"),
            Self::StillRunning => write!(f, "进程还没有退出，可以右键选“强制结束”"),
            Self::Refused(reason) if reason.to_lowercase().contains("not permitted") => {
                write!(f, "没有权限，需要 root 或进程所属的用户")
            }
            Self::Refused(reason) => write!(f, "{reason}"),
            Self::Connection(error) => write!(f, "{error}"),
        }
    }
}

/// The start of a script about one process. It prints `gone` and leaves if the
/// name is another one by now: the pid was reused meanwhile.
pub(super) fn same_process(process: &ProcessId, proc: &str) -> String {
    let ProcessId { pid, name } = process;
    let name = name.replace('\'', r"'\''");
    format!(
        r#"LC_ALL=C; export LC_ALL
name=
{{ IFS= read -r name <{proc}/{pid}/comm; }} 2>/dev/null
[ "$name" = '{name}' ] || {{ echo gone; exit; }}
"#
    )
}

/// Waits up to three seconds for the process to go; a zombie counts as gone.
fn end_script(process: &ProcessId, signal: Signal, proc: &str) -> String {
    let pid = process.pid;
    let check = same_process(process, proc);
    let signal = match signal {
        Signal::Terminate => "TERM",
        Signal::Kill => "KILL",
    };
    format!(
        r#"{check}error=$(kill -{signal} {pid} 2>&1) || {{ echo "refused $error"; exit; }}
for try in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
  kill -0 {pid} 2>/dev/null || {{ echo ended; exit; }}
  grep -q '^State:.*Z' {proc}/{pid}/status 2>/dev/null && {{ echo ended; exit; }}
  sleep 0.2 2>/dev/null || sleep 1
done
echo running
"#
    )
}

fn end_result(output: &str) -> Result<(), EndError> {
    let line = output.trim();
    match line {
        "ended" => Ok(()),
        "gone" => Err(EndError::Gone),
        "running" => Err(EndError::StillRunning),
        _ => Err(EndError::Refused(line.strip_prefix("refused ").unwrap_or(line).to_owned())),
    }
}

impl Session {
    /// Closes when collecting stopped.
    pub async fn watch_processes(
        &self,
    ) -> Result<mpsc::Receiver<Update<ProcessDetails>>, ConnectError> {
        self.watch_rows(PROBE, Sample::parse, Sample::rows).await
    }

    pub async fn end_process(&self, process: &ProcessId, signal: Signal) -> Result<(), EndError> {
        let script = end_script(process, signal, "/proc");
        let output = tokio::time::timeout(END_TIMEOUT, self.run_script(script.as_bytes()))
            .await
            .unwrap_or(Err(ConnectError::TimedOut))
            .map_err(EndError::Connection)?;
        end_result(&String::from_utf8_lossy(&output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = "@@page\n4096\n@@cpu\ncpu  100 0 0 900 0 0 0 0\ncpu0 1\ncpu1 1\n@@users\nroot:0\nwww:33\n@@process\n10 256 812 (python3)\n5 0 47 (kcompactd0)\n1 10 900 (redis-server)\n@@owner\n/proc/47/status:Uid:\t0\t0\t0\t0\n/proc/812/status:Uid:\t0\t33\t33\t33\n/proc/900/status:Uid:\t999\t999\t999\t999\n@@path\nlrwxrwxrwx 1 root root 0 Dec 27 10:00 /proc/47/exe\nlrwxrwxrwx 1 root root 0 Dec 27 10:00 /proc/812/exe -> /usr/bin/python3.12 (deleted)\n@@command\n==> /proc/47/cmdline <==\n\n==> /proc/812/cmdline <==\npython3 -c print(1)\nprint(2) \n==> /proc/900/cmdline <==\nredis-server *:6379 \n";

    fn row(rows: &[ProcessDetails], pid: u32) -> ProcessDetails {
        rows.iter().find(|row| row.process.pid == pid).unwrap().clone()
    }

    #[test]
    fn a_process_has_its_user_command_and_path() {
        let rows = Sample::parse(BEFORE).unwrap().rows(None);
        assert_eq!(rows.len(), 3);
        let python = row(&rows, 812);
        assert_eq!((python.user.as_str(), python.memory, python.cpu), ("www", 1024 * 1024, None));
        assert_eq!(python.command, "python3 -c print(1) print(2)");
        assert_eq!(python.path, "/usr/bin/python3.12 (deleted)");
        let kernel = row(&rows, 47);
        assert_eq!((kernel.command.as_str(), kernel.path.as_str()), ("", ""));
        assert_eq!(row(&rows, 900).user, "999", "no such user in the container's host");
    }

    #[test]
    fn cpu_use_is_measured_between_samples() {
        let now = BEFORE.replace("cpu  100 0 0 900", "cpu  150 0 0 950").replace("10 256 812", "30 256 812");
        let rows = Sample::parse(&now).unwrap().rows(Sample::parse(BEFORE).as_ref());
        assert_eq!(row(&rows, 812).cpu, Some(40.));
        assert_eq!(row(&rows, 47).cpu, Some(0.));
    }

    #[test]
    fn a_missing_permission_is_explained() {
        let error = end_result("refused sh: 3: kill: Operation not permitted\n").unwrap_err();
        assert!(error.to_string().contains("没有权限"));
    }

    /// Runs the script for real, which takes a Unix shell.
    #[cfg(unix)]
    mod ending {
        use super::*;
        use std::{path::Path, process::Command};

        /// Something to end that is not our child, so it does not stay as a zombie.
        fn start(proc: &Path, command: &str) -> ProcessId {
            let output = Command::new("sh")
                .args(["-c", &format!("{command} >/dev/null 2>&1 & echo $!")])
                .output()
                .unwrap();
            let pid = String::from_utf8(output.stdout).unwrap().trim().parse().unwrap();
            std::fs::create_dir_all(proc.join(format!("{pid}"))).unwrap();
            std::fs::write(proc.join(format!("{pid}/comm")), "it's a 'test'\n").unwrap();
            ProcessId { pid, name: "it's a 'test'".into() }
        }

        fn end(proc: &Path, process: &ProcessId, signal: Signal) -> Result<(), EndError> {
            let script = end_script(process, signal, proc.to_str().unwrap());
            let output = Command::new("sh").args(["-c", &script]).output().unwrap();
            end_result(&String::from_utf8(output.stdout).unwrap())
        }

        #[test]
        fn a_process_is_ended_once() {
            let proc = tempfile::tempdir().unwrap();
            let process = start(proc.path(), "exec sleep 60");
            end(proc.path(), &process, Signal::Terminate).unwrap();
            std::fs::remove_dir_all(proc.path().join(process.pid.to_string())).unwrap();
            assert!(matches!(end(proc.path(), &process, Signal::Terminate), Err(EndError::Gone)));
        }

        #[test]
        fn one_that_ignores_the_request_can_be_killed() {
            let proc = tempfile::tempdir().unwrap();
            let process = start(proc.path(), "exec sh -c 'trap \"\" TERM; while :; do sleep 1; done'");
            // Give it time to set its trap.
            std::thread::sleep(Duration::from_millis(300));
            let ended = end(proc.path(), &process, Signal::Terminate);
            assert!(matches!(ended, Err(EndError::StillRunning)), "{ended:?}");
            end(proc.path(), &process, Signal::Kill).unwrap();
        }

        #[test]
        fn a_reused_pid_is_left_alone() {
            let proc = tempfile::tempdir().unwrap();
            let process = start(proc.path(), "exec sleep 60");
            let other = ProcessId { name: "nginx".into(), ..process.clone() };
            assert!(matches!(end(proc.path(), &other, Signal::Kill), Err(EndError::Gone)));
            end(proc.path(), &process, Signal::Kill).unwrap();
        }
    }
}
