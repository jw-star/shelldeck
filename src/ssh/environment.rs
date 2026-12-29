//! The environment a process was started with, from /proc.

use std::{fmt, time::Duration};

use super::{
    client::{ConnectError, Session},
    processes::{ProcessId, same_process},
};

const TIMEOUT: Duration = Duration::from_secs(15);
/// Before the variables, which may contain anything but a zero.
const MARKER: &[u8] = b"@@environment\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Debug)]
pub enum EnvironmentError {
    /// It ended, or its pid is another process by now.
    Gone,
    NoPermission,
    Refused(String),
    Connection(ConnectError),
}

impl fmt::Display for EnvironmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => write!(f, "这个进程已经不在了"),
            Self::NoPermission => write!(f, "没有权限，需要 root 或进程所属的用户"),
            Self::Refused(reason) => write!(f, "读取失败：{reason}"),
            Self::Connection(error) => write!(f, "读取失败：{error}"),
        }
    }
}

fn script(process: &ProcessId, proc: &str) -> String {
    let check = same_process(process, proc);
    let file = format!("{proc}/{}/environ", process.pid);
    format!(
        r#"{check}error=$(cat {file} 2>&1 >/dev/null) || {{ echo "refused $error"; exit; }}
echo "@@environment"
cat {file} 2>/dev/null
"#
    )
}

/// By name. A program can overwrite its environment, so not all of it has to
/// make sense.
fn parse(output: &[u8]) -> Result<Vec<Variable>, EnvironmentError> {
    let Some(start) = output.windows(MARKER.len()).position(|window| window == MARKER) else {
        let text = String::from_utf8_lossy(output);
        return Err(match text.trim() {
            "gone" => EnvironmentError::Gone,
            reason if reason.contains("denied") || reason.contains("not permitted") => {
                EnvironmentError::NoPermission
            }
            reason => {
                EnvironmentError::Refused(reason.strip_prefix("refused ").unwrap_or(reason).into())
            }
        });
    };
    let mut variables: Vec<Variable> = output[start + MARKER.len()..]
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (name, value) = entry.split_once('=').unwrap_or((&entry, ""));
            Variable { name: name.into(), value: value.into() }
        })
        .collect();
    variables.sort_by_cached_key(|variable| (variable.name.to_lowercase(), variable.name.clone()));
    Ok(variables)
}

impl Session {
    pub async fn environment(&self, process: &ProcessId) -> Result<Vec<Variable>, EnvironmentError> {
        let output = tokio::time::timeout(TIMEOUT, self.run_script(script(process, "/proc").as_bytes()))
            .await
            .unwrap_or(Err(ConnectError::TimedOut))
            .map_err(EnvironmentError::Connection)?;
        parse(&output)
    }
}

/// Runs the script for real, which takes a Unix shell.
#[cfg(all(test, unix))]
mod tests {
    use std::{os::unix::fs::PermissionsExt, path::Path, process::Command};

    use super::*;

    fn read(proc: &Path, name: &str) -> Result<Vec<Variable>, EnvironmentError> {
        let process = ProcessId { pid: 12, name: name.into() };
        let script = script(&process, proc.to_str().unwrap());
        let output = Command::new("sh").args(["-c", &script]).output().unwrap();
        parse(&output.stdout)
    }

    fn proc(environ: &[u8]) -> tempfile::TempDir {
        let proc = tempfile::tempdir().unwrap();
        std::fs::create_dir(proc.path().join("12")).unwrap();
        std::fs::write(proc.path().join("12/comm"), "it's a 'test'\n").unwrap();
        std::fs::write(proc.path().join("12/environ"), environ).unwrap();
        proc
    }

    #[test]
    fn variables_are_sorted_and_keep_their_values() {
        let proc = proc("PATH=/bin:/usr/bin\0home=/根\0OPTS=-Da=b\nsecond line \0EMPTY=\0junk\0\0".as_bytes());
        let variables = read(proc.path(), "it's a 'test'").unwrap();
        let pairs: Vec<_> =
            variables.iter().map(|item| (item.name.as_str(), item.value.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("EMPTY", ""),
                ("home", "/根"),
                ("junk", ""),
                ("OPTS", "-Da=b\nsecond line "),
                ("PATH", "/bin:/usr/bin"),
            ]
        );
    }

    #[test]
    fn a_kernel_thread_has_none() {
        assert_eq!(read(proc(b"").path(), "it's a 'test'").unwrap(), []);
    }

    #[test]
    fn a_reused_pid_shows_nothing_of_the_other_process() {
        assert!(matches!(read(proc(b"A=1\0").path(), "nginx"), Err(EnvironmentError::Gone)));
    }

    #[test]
    fn the_processes_of_others_need_permission() {
        let proc = proc(b"A=1\0");
        let file = proc.path().join("12/environ");
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o000)).unwrap();
        let result = read(proc.path(), "it's a 'test'");
        assert!(matches!(result, Err(EnvironmentError::NoPermission)), "{result:?}");
    }
}
