//! Which folder the terminal's shell is in, from /proc: most shells do not
//! tell the terminal. Nothing is typed into the shell or set up for it.

use tokio::sync::mpsc;

use super::{
    client::{ConnectError, Session},
    probe::sections,
};

/// The shell and this script are started by the same sshd process, so the way
/// to the shell is up from here and down to the process with a terminal. A
/// shell started in that one, by `bash` or `sudo -i`, is followed too.
///
/// `cd` and `pwd` are part of the shell, which saves starting more programs than
/// `sleep`; some of those take whole seconds only. It leaves the folder again so
/// that a disk can be unmounted.
const PROBE: &str = r#"
LC_ALL=C; export LC_ALL
fields() {
  line=
  IFS= read -r line </proc/$1/stat || return 1
  set -- ${line##*) }
  parent=$2 tty=$5 front=$6
}
find_shell() {
  up=$$
  for level in 1 2 3 4; do
    fields "$up" || return
    up=$parent
    [ "$up" -gt 1 ] || return
    for entry in /proc/[0-9]*; do
      fields "${entry##*/}" || continue
      if [ "$parent" = "$up" ] && [ "$tty" != 0 ]; then
        shell=${entry##*/}
        return
      fi
    done
  done
}
is_shell() {
  comm=
  IFS= read -r comm </proc/$1/comm
  case $comm in sh|bash|zsh|fish|dash|ash|ksh|mksh) return 0;; esac
  return 1
}
exec 2>/dev/null
[ -r /proc/$$/stat ] || { echo "@@unsupported"; echo "@@end"; exit; }
shell=
while :; do
  [ -n "$shell" ] || find_shell
  echo "@@folder"
  if [ -n "$shell" ] && fields "$shell"; then
    { is_shell "$front" && cd "/proc/$front/cwd" && pwd -P; } ||
      { cd "/proc/$shell/cwd" && pwd -P; }
    cd /
  fi
  echo "@@end" || exit
  sleep 0.8 || sleep 1
done
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalFolder {
    At(String),
    /// The server has no /proc.
    Unsupported,
}

fn parse(sample: &str) -> Option<TerminalFolder> {
    let sections = sections(sample);
    if sections.contains_key("unsupported") {
        return Some(TerminalFolder::Unsupported);
    }
    let folder = sections.get("folder")?.first()?;
    // Neither a folder that was deleted nor a name that is not text can be opened.
    let is_usable = folder.starts_with('/') && !folder.contains(char::REPLACEMENT_CHARACTER);
    is_usable.then(|| TerminalFolder::At((*folder).to_owned()))
}

impl Session {
    /// Where the shell is, and every folder it changes to. Dropping the
    /// receiver ends it.
    pub async fn watch_terminal_folder(
        &self,
    ) -> Result<mpsc::Receiver<TerminalFolder>, ConnectError> {
        let mut samples = self.probe(PROBE).await?;
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let mut last = None;
            loop {
                let sample = tokio::select! {
                    sample = samples.recv() => sample,
                    _ = sender.closed() => return,
                };
                let Some(sample) = sample else {
                    return;
                };
                let folder = parse(&sample);
                if let Some(folder) = folder.filter(|folder| last.as_ref() != Some(folder)) {
                    last = Some(folder.clone());
                    if sender.send(folder).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(receiver)
    }
}

/// Runs the script for real, which takes a Unix shell.
#[cfg(all(test, unix))]
mod tests {
    use std::{
        io::{BufRead as _, BufReader},
        path::Path,
        process::{Command, Stdio},
    };

    use super::*;

    /// A process in a made-up /proc.
    fn add(proc: &Path, pid: u32, parent: u32, tty: u32, front: u32, name: &str, folder: &Path) {
        let dir = proc.join(pid.to_string());
        std::fs::create_dir(&dir).unwrap();
        let stat = format!("{pid} ({name}) S {parent} {pid} {pid} {tty} {front} 0\n");
        std::fs::write(dir.join("stat"), stat).unwrap();
        std::fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
        std::os::unix::fs::symlink(folder, dir.join("cwd")).unwrap();
    }

    /// The script takes itself for process 100, started by sshd, process 50.
    fn sample(proc: &Path) -> Option<TerminalFolder> {
        let script = PROBE.replace("/proc", proc.to_str().unwrap()).replace("$$", "100");
        let mut child = Command::new("sh")
            .args(["-c", &script])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
        let text: String =
            lines.take_while(|line| line != "@@end").map(|line| line + "\n").collect();
        child.kill().unwrap();
        child.wait().unwrap();
        parse(&text)
    }

    /// The folders of the login shell and of another one.
    fn server() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        let (login, other) = (base.join("项目 a"), base.join("other"));
        for folder in [&login, &other, &base.join("proc")] {
            std::fs::create_dir(folder).unwrap();
        }
        let proc = base.join("proc");
        add(&proc, 1, 0, 0, 0, "systemd", &other);
        // Somebody at the console, and in another session.
        add(&proc, 7, 1, 1025, 7, "bash", &other);
        add(&proc, 40, 1, 0, 0, "sshd", &other);
        add(&proc, 50, 40, 0, 0, "sshd: me@pts/0 (x)", &other);
        add(&proc, 60, 40, 0, 0, "sshd", &other);
        add(&proc, 61, 60, 34817, 61, "bash", &other);
        add(&proc, 100, 50, 0, 0, "sh", &other);
        (root, login, other)
    }

    fn at(folder: &Path) -> Option<TerminalFolder> {
        Some(TerminalFolder::At(folder.to_str().unwrap().into()))
    }

    #[test]
    fn the_shell_of_the_same_connection_is_found() {
        let (root, login, _) = server();
        add(&root.path().join("proc"), 70, 50, 34816, 70, "bash", &login);
        assert_eq!(sample(&root.path().join("proc")), at(&login));
    }

    #[test]
    fn a_shell_in_the_shell_is_followed_but_no_other_program() {
        for (name, follows) in [("zsh", true), ("make", false)] {
            let (root, login, other) = server();
            let proc = root.path().join("proc");
            add(&proc, 70, 50, 34816, 80, "bash", &login);
            add(&proc, 80, 70, 34816, 80, name, &other);
            assert_eq!(sample(&proc), at(if follows { &other } else { &login }), "{name}");
        }
    }

    #[test]
    fn an_unreadable_shell_in_the_shell_changes_nothing() {
        let (root, login, _) = server();
        let proc = root.path().join("proc");
        add(&proc, 70, 50, 34816, 80, "bash", &login);
        add(&proc, 80, 70, 34816, 80, "bash", &root.path().join("missing"));
        assert_eq!(sample(&proc), at(&login));
    }

    #[test]
    fn without_a_shell_or_proc_there_is_no_folder() {
        let (root, ..) = server();
        assert_eq!(sample(&root.path().join("proc")), None);
        assert_eq!(sample(&root.path().join("nothing")), Some(TerminalFolder::Unsupported));
    }
}
