//! Against real servers on loopback: the system's OpenSSH for keys, shells and
//! files, and a small russh server for password logins, which an unprivileged
//! sshd cannot check.

// It needs the system's sshd and Unix permissions.
#![cfg(unix)]

use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{StreamExt as _, channel::mpsc};
use russh::{
    MethodKind, MethodSet,
    keys::{Algorithm, PrivateKey},
    server::{self, Auth, Response, Server as _},
};
use shelldeck::preview::{self, EDIT_LIMIT, Extent, Part, TEXT_LIMIT};
use shelldeck::ssh::{
    AuthMethod, ConnectError, GridSize, Prompt, Session, ShellInput, ShellOutput, Target,
    client::{Secret, ServerAddress, connect},
    hostkeys::HostKeyStore,
    sftp::{FileError, RemotePath},
    probe::Update,
    proxy::{Proxy, ProxyError, ProxyKind, ProxyServer},
    processes::{EndError, ProcessId, Signal},
    vitals::VitalsUpdate,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::watch,
};

const SIZE: GridSize = GridSize { columns: 80, rows: 24, cell_width: 8, cell_height: 18 };

struct Sshd {
    dir: TempDir,
    port: u16,
    child: Child,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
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

impl Sshd {
    fn start() -> Self {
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
    fn start_with_fragile_files() -> Self {
        let mut sshd = Self::start();
        sshd.child.kill().unwrap();
        sshd.child.wait().unwrap();
        let limited = "trap '' XFSZ; ulimit -f 8; exec /usr/libexec/sftp-server";
        sshd.child = Self::spawn_with(sshd.dir.path(), sshd.port, limited);
        sshd
    }

    fn spawn(dir: &Path, port: u16) -> Child {
        Self::spawn_with(dir, port, "/usr/libexec/sftp-server")
    }

    fn spawn_with(dir: &Path, port: u16, sftp: &str) -> Child {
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

    fn replace_host_key(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        for name in ["host", "host.pub"] {
            std::fs::remove_file(self.dir.path().join(name)).unwrap();
        }
        keygen(&self.dir.path().join("host"), "");
        self.child = Self::spawn(self.dir.path(), self.port);
    }

    fn hosts(&self) -> HostKeyStore {
        HostKeyStore::new(self.dir.path().join("known_hosts"))
    }

    fn target(&self, key: &str) -> Target {
        Target {
            host: "127.0.0.1".into(),
            port: self.port,
            user: std::env::var("USER").unwrap(),
            auth: AuthMethod::KeyFile(self.dir.path().join(key)),
            secret: None,
            proxy: None,
        }
    }

    async fn session(&self) -> Session {
        log_in(self.target("client"), self.hosts(), Answers::trusting(&[])).await.0.unwrap()
    }
}

struct Answers {
    trust: bool,
    secrets: Vec<&'static str>,
}

impl Answers {
    fn trusting(secrets: &[&'static str]) -> Self {
        Self { trust: true, secrets: secrets.to_vec() }
    }
}

/// Connects while answering prompts. Returns the prompts in order.
async fn log_in(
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

#[tokio::test(flavor = "multi_thread")]
async fn the_host_key_is_confirmed_once_and_a_new_one_is_blocked() {
    let mut sshd = Sshd::start();
    let (declined, _) =
        log_in(sshd.target("client"), sshd.hosts(), Answers { trust: false, secrets: vec![] }).await;
    assert!(matches!(declined, Err(ConnectError::Cancelled)));

    let (first, prompts) = log_in(sshd.target("client"), sshd.hosts(), Answers::trusting(&[])).await;
    assert!(first.is_ok());
    assert_eq!(prompts, ["host key"]);
    let (second, prompts) = log_in(sshd.target("client"), sshd.hosts(), Answers::trusting(&[])).await;
    assert!(second.is_ok());
    assert!(prompts.is_empty());

    sshd.replace_host_key();
    let (changed, prompts) = log_in(sshd.target("client"), sshd.hosts(), Answers::trusting(&[])).await;
    let Err(ConnectError::HostKeyChanged { known, offered, .. }) = changed else {
        panic!("a changed host key was not blocked");
    };
    assert!(prompts.is_empty(), "a changed key must not be offered for approval");
    assert_eq!(known.len(), 1);
    assert_ne!(known[0], offered);

    sshd.hosts().forget("127.0.0.1", sshd.port).unwrap();
    let (again, prompts) = log_in(sshd.target("client"), sshd.hosts(), Answers::trusting(&[])).await;
    assert!(again.is_ok());
    assert_eq!(prompts, ["host key"]);
}

/// OpenSSH's own SOCKS5 proxy, on a connection to `sshd`.
fn start_socks_proxy(sshd: &Sshd) -> (Child, u16) {
    let port = free_port();
    let child = Command::new("ssh")
        .args(["-F", "/dev/null", "-N", "-q", "-o", "StrictHostKeyChecking=no"])
        .args(["-o", "UserKnownHostsFile=/dev/null", "-o", "IdentitiesOnly=yes"])
        .args(["-o", "BatchMode=yes", "-D", &format!("127.0.0.1:{port}")])
        .args(["-p", &sshd.port.to_string(), "-i"])
        .arg(sshd.dir.path().join("client"))
        .arg("127.0.0.1")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "the proxy did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    (child, port)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_is_reached_through_a_socks_proxy() {
    let sshd = Sshd::start();
    let (mut proxy, port) = start_socks_proxy(&sshd);
    let server =
        ProxyServer { kind: ProxyKind::Socks5, host: "127.0.0.1".into(), port, user: None };
    let target = |port| Target {
        host: "localhost".into(),
        port,
        proxy: Some(Proxy { server: server.clone(), password: None }),
        ..sshd.target("client")
    };
    let (session, prompts) = log_in(target(sshd.port), sshd.hosts(), Answers::trusting(&[])).await;
    let (refused, _) = log_in(target(free_port()), sshd.hosts(), Answers::trusting(&[])).await;
    proxy.kill().unwrap();
    proxy.wait().unwrap();

    assert_eq!(session.unwrap().address, ServerAddress::Name("localhost".into()));
    assert_eq!(prompts, ["host key"], "the key is checked under the server's own name");
    assert_eq!(sshd.hosts().known_keys("localhost", sshd.port).unwrap().len(), 1);
    let refused = refused.err();
    assert!(matches!(refused, Some(ConnectError::Proxy(ProxyError::Dropped))), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_that_gives_up_after_saying_yes_is_blamed() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        // The end of the request, so that closing does not reset the connection.
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
    });
    let dir = TempDir::new().unwrap();
    let server = ProxyServer { kind: ProxyKind::Http, host: "127.0.0.1".into(), port, user: None };
    let target = Target {
        host: "server.invalid".into(),
        port: 22,
        user: "root".into(),
        auth: AuthMethod::Password,
        secret: None,
        proxy: Some(Proxy { server, password: None }),
    };
    let hosts = HostKeyStore::new(dir.path().join("known_hosts"));
    let error = log_in(target, hosts, Answers::trusting(&[])).await.0.err();
    assert!(matches!(error, Some(ConnectError::Proxy(ProxyError::Dropped))), "{error:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_key_asks_for_its_passphrase_until_it_opens() {
    let sshd = Sshd::start();
    let answers = Answers::trusting(&["wrong", "open sesame"]);
    let (session, prompts) = log_in(sshd.target("locked"), sshd.hosts(), answers).await;
    assert_eq!(session.unwrap().secret, Some(Secret::new("open sesame")));
    assert_eq!(prompts, ["host key", "Passphrase retry=false", "Passphrase retry=true"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shell_follows_input_and_resizes_and_reports_its_exit() {
    let sshd = Sshd::start();
    let (input, mut output) = sshd.session().await.open_shell(SIZE).await.unwrap();
    input.send(ShellInput::Resize(GridSize { columns: 123, rows: 45, ..SIZE })).unwrap();
    input.send(ShellInput::Data(b"stty size; exit 7\r".to_vec())).unwrap();
    let mut text = Vec::new();
    let end = loop {
        match tokio::time::timeout(Duration::from_secs(20), output.recv()).await.unwrap().unwrap() {
            ShellOutput::Data(data) => text.extend(data),
            end => break end,
        }
    };
    assert!(String::from_utf8_lossy(&text).contains("45 123"));
    assert_eq!(end, ShellOutput::Exited { status: Some(7) });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_proc_says_so() {
    let sshd = Sshd::start();
    let mut updates = sshd.session().await.watch_vitals().await.unwrap();
    let update = tokio::time::timeout(Duration::from_secs(20), updates.recv()).await.unwrap();
    assert!(matches!(update, Some(VitalsUpdate::Unsupported)), "{update:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_ss_says_so_and_closes() {
    let sshd = Sshd::start();
    let mut updates = sshd.session().await.watch_ports().await.unwrap();
    let next = Duration::from_secs(20);
    let update = tokio::time::timeout(next, updates.recv()).await.unwrap();
    assert!(matches!(update, Some(Update::Unsupported)), "{update:?}");
    assert!(tokio::time::timeout(next, updates.recv()).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn processes_need_proc() {
    let sshd = Sshd::start();
    let session = sshd.session().await;
    assert_eq!(session.address, ServerAddress::Ip([127, 0, 0, 1].into()));
    let mut updates = session.watch_processes().await.unwrap();
    let update = tokio::time::timeout(Duration::from_secs(20), updates.recv()).await.unwrap();
    assert!(matches!(update, Some(Update::Unsupported)), "{update:?}");
    // Our own pid: without /proc to check the name, it must be left alone.
    let process = ProcessId { pid: std::process::id(), name: "ssh".into() };
    let ended = session.end_process(&process, Signal::Terminate).await;
    assert!(matches!(ended, Err(EndError::Gone)), "{ended:?}");
}

fn remote(path: &Path) -> RemotePath {
    RemotePath::from(path.to_owned())
}

fn progress() -> watch::Sender<shelldeck::ssh::sftp::Progress> {
    watch::channel(Default::default()).0
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_survive_a_round_trip() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (local, server, back) =
        (root.path().join("项目"), root.path().join("server"), root.path().join("back"));
    for folder in [&local.join("sub"), &server, &back] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let large: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(local.join("large.bin"), &large).unwrap();
    std::fs::write(local.join("sub/空.txt"), "").unwrap();
    std::fs::write(local.join("run.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(local.join("run.sh"), PermissionsExt::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(&local, local.join("loop")).unwrap();

    let sender = progress();
    let watcher = sender.subscribe();
    let summary = files.upload(local.clone(), remote(&server), sender).await.unwrap();
    assert_eq!(summary.skipped, 1, "a link to a folder is not followed");
    let last = *watcher.borrow();
    assert_eq!((last.done, last.total), (3_000_010, 3_000_010));
    let mode = std::fs::metadata(server.join("项目/run.sh")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);

    // Uploading again overwrites the files and leaves the rest of the folder alone.
    let script = server.join("项目/run.sh");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(&script, "a longer text that has to go").unwrap();
    std::fs::write(server.join("项目/only-here"), "kept").unwrap();
    files.upload(local.clone(), remote(&server), progress()).await.unwrap();
    assert_eq!(std::fs::read(&script).unwrap(), std::fs::read(local.join("run.sh")).unwrap());
    assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::read(server.join("项目/only-here")).unwrap(), b"kept");
    std::fs::remove_file(server.join("项目/only-here")).unwrap();

    let uploaded = remote(&server.join("项目"));
    let (saved, _) = files.download(uploaded.clone(), back.clone(), progress()).await.unwrap();
    assert_eq!(saved, back.join("项目"));
    assert_eq!(std::fs::read(saved.join("large.bin")).unwrap(), large);
    assert_eq!(std::fs::read(saved.join("sub/空.txt")).unwrap(), b"");

    // The same goes for downloading again, even twice at once.
    std::fs::write(saved.join("large.bin"), "old").unwrap();
    std::fs::write(saved.join("only-here"), "kept").unwrap();
    let (one, two) = tokio::join!(
        files.download(uploaded.clone(), back.clone(), progress()),
        files.download(uploaded, back.clone(), progress()),
    );
    assert_eq!((one.unwrap().0, two.unwrap().0), (saved.clone(), saved.clone()));
    assert_eq!(std::fs::read(saved.join("large.bin")).unwrap(), large);
    assert_eq!(std::fs::read(saved.join("only-here")).unwrap(), b"kept");
    assert_eq!(std::fs::read_dir(&back).unwrap().count(), 1);
    let names = std::fs::read_dir(&saved).unwrap().map(|item| item.unwrap().file_name());
    assert_eq!(names.count(), 4, "no part files are left");
}

/// What is in a folder, by name. Files may be cleaned up while it looks.
fn contents(folder: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let read = |item: std::fs::DirEntry| match std::fs::read(item.path()) {
        Ok(bytes) => Some((item.file_name().into_string().unwrap(), bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{:?}: {error}", item.path()),
    };
    std::fs::read_dir(folder).unwrap().filter_map(|item| read(item.unwrap())).collect()
}

/// Every one is large enough to take several writes.
fn write_many(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    for number in 0..40_u8 {
        std::fs::write(folder.join(format!("{number:02}")), vec![number; 300_000]).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn many_files_arrive_complete_and_are_all_counted() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (local, server, back) =
        (root.path().join("many"), root.path().join("server"), root.path().join("back"));
    write_many(&local);
    std::fs::create_dir(&server).unwrap();
    std::fs::create_dir(&back).unwrap();

    let sender = progress();
    let sent = sender.subscribe();
    files.upload(local.clone(), remote(&server), sender).await.unwrap();
    assert!(contents(&server.join("many")) == contents(&local));
    assert_eq!((sent.borrow().done, sent.borrow().total), (12_000_000, 12_000_000));

    let sender = progress();
    let received = sender.subscribe();
    files.download(remote(&server.join("many")), back.clone(), sender).await.unwrap();
    assert!(contents(&back.join("many")) == contents(&local));
    assert_eq!((received.borrow().done, received.borrow().total), (12_000_000, 12_000_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_bad_file_stops_the_folder_and_leaves_nothing_half_done() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (local, server, back) =
        (root.path().join("many"), root.path().join("server"), root.path().join("back"));
    write_many(&local);
    std::fs::create_dir(&server).unwrap();
    std::fs::create_dir(&back).unwrap();
    let whole = contents(&local);
    std::fs::set_permissions(local.join("20"), PermissionsExt::from_mode(0o000)).unwrap();

    assert!(files.upload(local.clone(), remote(&server), progress()).await.is_err());
    // What was cut off is removed from the server after the upload has failed.
    let deadline = Instant::now() + Duration::from_secs(10);
    let is_whole = |folder: &Path| contents(folder).iter().all(|file| whole.get(file.0) == Some(file.1));
    while !is_whole(&server.join("many")) {
        assert!(Instant::now() < deadline, "half an upload is left on the server");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(files.download(remote(&local), back.clone(), progress()).await.is_err());
    let names: Vec<String> = contents(&back.join("many")).into_keys().collect();
    assert!(is_whole(&back.join("many")), "half a download is left: {names:?}");

    // The connection still has all its places.
    std::fs::set_permissions(local.join("20"), PermissionsExt::from_mode(0o600)).unwrap();
    files.upload(local.clone(), remote(&server), progress()).await.unwrap();
    assert!(contents(&server.join("many")) == whole);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_leaves_the_old_file_alone() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (source, back) = (root.path().join("a.txt"), root.path().join("back"));
    std::fs::create_dir(&back).unwrap();
    std::fs::write(&source, "new").unwrap();
    std::fs::write(back.join("a.txt"), "old").unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(files.download(remote(&source), back.clone(), progress()).await.is_err());
    assert_eq!(std::fs::read(back.join("a.txt")).unwrap(), b"old");

    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o600)).unwrap();
    files.download(remote(&source), back.clone(), progress()).await.unwrap();
    assert_eq!(std::fs::read(back.join("a.txt")).unwrap(), b"new");
}

#[tokio::test(flavor = "multi_thread")]
async fn previews_read_no_more_than_they_show() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let load = |name: &str| preview::load(files.clone(), remote(&root.path().join(name)), Extent::Glance);
    let lines: String = (0..400_000).map(|number| format!("line {number}\n")).collect();
    assert!(lines.len() as u64 > TEXT_LIMIT);
    std::fs::write(root.path().join("app.log"), &lines).unwrap();
    std::fs::write(root.path().join("data.txt"), &lines).unwrap();
    std::fs::write(root.path().join("空"), "").unwrap();
    std::fs::write(root.path().join("tool"), b"\x7fELF\0\0").unwrap();
    std::os::unix::fs::symlink("data.txt", root.path().join("link")).unwrap();
    assert!(Command::new("mkfifo").arg(root.path().join("pipe")).status().unwrap().success());

    let log = load("app.log").await.unwrap();
    assert_eq!((log.size, log.part), (lines.len() as u64, Part::End));
    let end = log.text.text;
    assert!(end.starts_with("line ") && end.ends_with("line 399999\n") && lines.ends_with(&end));

    let start = load("link").await.unwrap();
    assert_eq!(start.part, Part::Start);
    assert!(start.text.text.len() as u64 <= TEXT_LIMIT && lines.starts_with(&(start.text.text + "\n")));

    let empty = load("空").await.unwrap();
    assert_eq!((empty.text.text.as_str(), empty.part), ("", Part::All));
    assert!(matches!(load("tool").await, Err(FileError::NotText)));
    let check = |name: &str| preview::check_text(&files, remote(&root.path().join(name)));
    assert!(matches!(check("tool").await, Err(FileError::NotText)));
    assert!(check("app.log").await.is_ok());
    // Opening a pipe would wait for a writer.
    assert!(matches!(load("pipe").await, Err(FileError::NotAFile)));
    assert!(matches!(load("missing").await, Err(FileError::Remote(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_file_is_read_whole_when_asked_up_to_a_limit() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let path = root.path().join("app.log");
    let load = || preview::load(files.clone(), remote(&path), Extent::Whole);
    let longest = "0123456\n".repeat(EDIT_LIMIT as usize / 8);
    std::fs::write(&path, &longest).unwrap();
    let whole = load().await.unwrap();
    assert_eq!((whole.part, whole.size), (Part::All, EDIT_LIMIT));
    assert!(whole.text.format.is_some() && whole.text.text == longest);

    std::fs::write(&path, longest + "x").unwrap();
    let part = load().await.unwrap();
    assert!(part.part == Part::End && part.text.format.is_none());
    assert_eq!(part.bytes.len() as u64, TEXT_LIMIT);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_folder_does_not_follow_links() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (doomed, kept) = (root.path().join("doomed"), root.path().join("kept"));
    std::fs::create_dir_all(doomed.join("deep/er")).unwrap();
    std::fs::create_dir(&kept).unwrap();
    std::fs::write(kept.join("file"), "x").unwrap();
    std::os::unix::fs::symlink(&kept, doomed.join("deep/link")).unwrap();
    files.remove(vec![remote(&doomed)]).await.unwrap();
    assert!(!doomed.exists());
    assert!(kept.join("file").exists());

    std::fs::create_dir_all(doomed.join("locked")).unwrap();
    std::fs::write(doomed.join("locked/file"), "").unwrap();
    files.set_mode(remote(&doomed.join("locked")), 0o500).await.unwrap();
    assert_eq!(files.mode(remote(&doomed.join("locked"))).await.unwrap(), 0o500);
    let refused = files.remove(vec![remote(&doomed)]).await.unwrap_err();
    assert!(refused.to_string().contains("Permission denied"), "{refused}");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2, "the mark is gone");
    files.set_mode(remote(&doomed.join("locked")), 0o700).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn listing_sorts_folders_first_and_renaming_never_replaces() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    std::fs::create_dir(root.path().join("zoo")).unwrap();
    std::fs::write(root.path().join("a"), "1").unwrap();
    std::fs::write(root.path().join("B"), "2").unwrap();
    let names = |entries: Vec<shelldeck::ssh::sftp::Entry>| -> Vec<String> {
        entries.iter().map(|entry| entry.name.to_string()).collect()
    };
    assert_eq!(names(files.list(remote(root.path())).await.unwrap()), ["zoo", "a", "B"]);
    let clash = files.rename(remote(&root.path().join("a")), remote(&root.path().join("B"))).await;
    assert!(matches!(clash, Err(FileError::AlreadyExists(_))));
    assert_eq!(std::fs::read(root.path().join("B")).unwrap(), b"2");
    let clash = files.create_file(remote(&root.path().join("B"))).await;
    assert!(matches!(clash, Err(FileError::AlreadyExists(_))));
    assert_eq!(std::fs::read(root.path().join("B")).unwrap(), b"2");
    files.create_file(remote(&root.path().join("新 文件"))).await.unwrap();
    assert_eq!(std::fs::read(root.path().join("新 文件")).unwrap(), b"");
    let missing = files.list(remote(&root.path().join("nope"))).await;
    assert!(matches!(missing, Err(FileError::Remote(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn listing_names_the_owners() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    std::fs::write(root.path().join("file"), "12345").unwrap();
    std::fs::create_dir(root.path().join("folder")).unwrap();
    std::os::unix::fs::symlink("nowhere", root.path().join("link")).unwrap();
    let expected = Command::new("stat")
        .args(["-f", "%Su/%Sg"])
        .arg(root.path().join("file"))
        .output()
        .unwrap();
    let expected = String::from_utf8(expected.stdout).unwrap();
    let entries = files.list(remote(root.path())).await.unwrap();
    assert_eq!(entries.len(), 3);
    for entry in entries {
        let owner = entry.owner.unwrap();
        assert_eq!(format!("{}/{}", owner.user, owner.group), expected.trim());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_replaces_only_what_was_read() {
    let sshd = Sshd::start();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let (path, link) = (root.path().join("app.conf"), root.path().join("link"));
    std::fs::write(&path, "port = 1\nmore\n").unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let old = b"port = 1\nmore\n".to_vec();
    files.replace(remote(&link), Some(old.clone()), b"port = 2\n".to_vec()).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"port = 2\n");
    assert!(link.is_symlink());
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);

    let clash = files.replace(remote(&path), Some(old.clone()), b"mine".to_vec()).await;
    assert!(matches!(clash, Err(FileError::Changed)));
    assert_eq!(std::fs::read(&path).unwrap(), b"port = 2\n");
    files.replace(remote(&path), None, b"mine".to_vec()).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");

    std::fs::remove_file(&path).unwrap();
    let gone = files.replace(remote(&path), Some(b"mine".to_vec()), b"new".to_vec()).await;
    assert!(matches!(gone, Err(FileError::Changed)) && !path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_says_what_became_of_the_file() {
    let sshd = Sshd::start_with_fragile_files();
    let files = sshd.session().await.open_files().await.unwrap();
    let root = TempDir::new().unwrap();
    let path = root.path().join("app.conf");
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o400)).unwrap();
    let refused = files.replace(remote(&path), None, b"new".to_vec()).await;
    assert!(matches!(refused, Err(FileError::Remote(_))));
    assert_eq!(std::fs::read(&path).unwrap(), b"old");

    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
    let broken = files.replace(remote(&path), Some(b"old".to_vec()), vec![b'x'; 100_000]).await;
    assert!(matches!(broken, Err(FileError::Unfinished(_))), "{broken:?}");
}

/// Accepts "secret", by password or as a keyboard-interactive answer.
#[derive(Clone)]
struct PasswordServer {
    method: MethodKind,
}

impl server::Server for PasswordServer {
    type Handler = Self;

    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl PasswordServer {
    fn verdict(&self, accepted: bool) -> Auth {
        if accepted {
            return Auth::Accept;
        }
        Auth::Reject {
            proceed_with_methods: Some(MethodSet::from(&[self.method][..])),
            partial_success: false,
        }
    }
}

impl server::Handler for PasswordServer {
    type Error = russh::Error;

    async fn auth_none(&mut self, _: &str) -> Result<Auth, Self::Error> {
        Ok(self.verdict(false))
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(self.verdict(password == "secret"))
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(mut response) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            });
        };
        let accepted = response.next().is_some_and(|answer| answer.as_ref() == b"secret");
        Ok(self.verdict(accepted))
    }
}

async fn password_login(
    method: MethodKind,
    saved: Option<&str>,
    secrets: &[&'static str],
) -> (Result<Session, ConnectError>, Vec<String>) {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let mut config = server::Config::default();
    config.keys = vec![key];
    config.auth_rejection_time = Duration::ZERO;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut server = PasswordServer { method };
        server.run_on_socket(Arc::new(config), &listener).await
    });
    let dir = TempDir::new().unwrap();
    let target = Target {
        host: "127.0.0.1".into(),
        port,
        user: "root".into(),
        auth: AuthMethod::Password,
        secret: saved.map(Secret::new),
        proxy: None,
    };
    let hosts = HostKeyStore::new(dir.path().join("known_hosts"));
    log_in(target, hosts, Answers::trusting(secrets)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn passwords_are_asked_for_again_when_refused() {
    let (session, prompts) = password_login(MethodKind::Password, None, &["nope", "secret"]).await;
    assert_eq!(session.unwrap().secret, Some(Secret::new("secret")));
    assert_eq!(prompts, ["host key", "Password retry=false", "Password retry=true"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_password_is_used_without_asking() {
    let (session, prompts) = password_login(MethodKind::Password, Some("secret"), &[]).await;
    assert!(session.is_ok());
    assert_eq!(prompts, ["host key"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn keyboard_interactive_servers_take_the_password_too() {
    let (session, _) = password_login(MethodKind::KeyboardInteractive, None, &["secret"]).await;
    assert!(session.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn three_wrong_passwords_end_the_attempt() {
    let (session, prompts) = password_login(MethodKind::Password, None, &["a", "b", "c", "d"]).await;
    assert!(matches!(session, Err(ConnectError::Refused { .. })));
    assert_eq!(prompts.len(), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn reading_the_shell_history_works_against_a_real_login() {
    let sshd = Sshd::start();
    let session = sshd.session().await;
    // Whose history this is depends on the machine, so only the call is checked.
    session.shell_history().await.unwrap();
}
