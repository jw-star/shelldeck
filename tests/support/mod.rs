//! The system's OpenSSH as a server of its own, and a way to log in to it.

use std::{
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use futures::{StreamExt as _, channel::mpsc};
use shelldeck::ssh::{
    AuthMethod, ConnectError, Prompt, Session, Target,
    client::{Secret, connect},
    hostkeys::HostKeyStore,
};
use tempfile::TempDir;

pub struct Sshd {
    pub dir: TempDir,
    pub port: u16,
    pub child: Child,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn keygen(path: &Path, passphrase: &str) {
    let status = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", passphrase, "-f"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

/// Where Debian and Ubuntu keep it, and macOS.
const SFTP_SERVER: &str = if cfg!(target_os = "linux") {
    "/usr/lib/openssh/sftp-server"
} else {
    "/usr/libexec/sftp-server"
};

impl Sshd {
    pub fn start() -> Self {
        let dir = TempDir::new().unwrap();
        keygen(&dir.path().join("host"), "");
        keygen(&dir.path().join("client"), "");
        keygen(&dir.path().join("locked"), "open sesame");
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        std::fs::write(
            dir.path().join("authorized_keys"),
            read("client.pub") + &read("locked.pub"),
        )
        .unwrap();
        let port = free_port();
        let child = Self::spawn(dir.path(), port);
        Self { dir, port, child }
    }

    /// Its file server ends when a file gets larger than a few blocks.
    pub fn start_with_fragile_files() -> Self {
        let mut sshd = Self::start();
        sshd.child.kill().unwrap();
        sshd.child.wait().unwrap();
        let limited = format!("trap '' XFSZ; ulimit -f 8; exec {SFTP_SERVER}");
        sshd.child = Self::spawn_with(sshd.dir.path(), sshd.port, &limited);
        sshd
    }

    pub fn spawn(dir: &Path, port: u16) -> Child {
        Self::spawn_with(dir, port, SFTP_SERVER)
    }

    pub fn spawn_with(dir: &Path, port: u16, sftp: &str) -> Child {
        let dir_text = dir.display();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {dir_text}/host\nPidFile none\n\
             AuthorizedKeysFile {dir_text}/authorized_keys\nStrictModes no\nUsePAM no\n\
             PasswordAuthentication no\nSubsystem sftp {sftp}\n"
        );
        std::fs::write(dir.join("config"), config).unwrap();
        let child = Command::new("/usr/sbin/sshd")
            .arg("-D")
            .arg("-f")
            .arg(dir.join("config"))
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "sshd did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        child
    }

    pub fn replace_host_key(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        for name in ["host", "host.pub"] {
            std::fs::remove_file(self.dir.path().join(name)).unwrap();
        }
        keygen(&self.dir.path().join("host"), "");
        self.child = Self::spawn(self.dir.path(), self.port);
    }

    pub fn hosts(&self) -> HostKeyStore {
        HostKeyStore::new(self.dir.path().join("known_hosts"))
    }

    pub fn target(&self, key: &str) -> Target {
        Target {
            host: "127.0.0.1".into(),
            port: self.port,
            user: std::env::var("USER").unwrap(),
            auth: AuthMethod::KeyFile(self.dir.path().join(key)),
            secret: None,
            proxy: None,
        }
    }

    pub async fn session(&self) -> Session {
        log_in(self.target("client"), self.hosts(), Answers::trusting(&[])).await.0.unwrap()
    }
}

pub struct Answers {
    pub trust: bool,
    pub secrets: Vec<&'static str>,
}

impl Answers {
    pub fn trusting(secrets: &[&'static str]) -> Self {
        Self { trust: true, secrets: secrets.to_vec() }
    }
}

/// Connects while answering prompts. Returns the prompts in order.
pub async fn log_in(
    target: Target,
    hosts: HostKeyStore,
    answers: Answers,
) -> (Result<Session, ConnectError>, Vec<String>) {
    let (sender, mut prompts) = mpsc::unbounded();
    let connecting = tokio::spawn(connect(target, hosts, sender));
    let mut secrets = answers.secrets.into_iter();
    let mut seen = Vec::new();
    while let Some(prompt) = prompts.next().await {
        match prompt {
            Prompt::HostKey(prompt) => {
                assert!(prompt.fingerprint.starts_with("SHA256:"));
                seen.push("host key".to_owned());
                let _ = prompt.reply.send(answers.trust);
            }
            Prompt::Secret(prompt) => {
                seen.push(format!("{:?} retry={}", prompt.kind, prompt.retry));
                if let Some(secret) = secrets.next() {
                    let _ = prompt.reply.send(Secret::new(secret));
                }
            }
        }
    }
    (connecting.await.unwrap(), seen)
}
