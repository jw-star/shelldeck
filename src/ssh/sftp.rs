//! Remote files: listing, changing and transferring them.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use futures::{StreamExt as _, stream};
use russh::{ChannelStream, client::Msg};
use russh_sftp::{
    client::{
        Config, RawSftpSession, SftpSession,
        error::Error as SftpError,
        fs::{DirEntry, Metadata},
    },
    protocol::{File, FileAttributes, FileType, OpenFlags, StatusCode},
};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::watch,
};

use super::{
    client::{ConnectError, Session},
    link::PATIENCE,
    local_names::{LocalNames, local_name},
};

mod listing;
mod reader;
mod save;
mod slots;

pub use listing::Owner;
pub use reader::Reader;
use slots::Slots;

/// Keeps the server's bytes: names are not always UTF-8.
pub type RemotePath = russh_sftp::protocol::SftpString;

const MAX_LINK_LOOKUPS: usize = 32;
const COPY_BUFFER: usize = 256 * 1024;
const PART_SUFFIX: &str = "shelldeck-part";

#[derive(Debug)]
pub enum FileError {
    Remote(SftpError),
    Local(io::Error),
    AlreadyExists(String),
    /// The server sent a name that would leave the target folder.
    UnsafeName(String),
    /// A pipe or a device, which may never answer.
    NotAFile,
    /// Neither shown nor given to a text editor.
    NotText,
    /// Someone else changed or removed the file meanwhile.
    Changed,
    /// Writing stopped halfway, and the old contents could not be put back.
    Unfinished(Box<FileError>),
    Cancelled,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remote(SftpError::Status(status)) => match status.status_code {
                StatusCode::NoSuchFile => write!(f, "文件或目录不存在"),
                StatusCode::PermissionDenied => write!(f, "没有权限"),
                _ => write!(f, "服务器拒绝了操作：{}", status.error_message),
            },
            Self::Remote(SftpError::Timeout) => write!(f, "服务器响应超时"),
            Self::Remote(error) => write!(f, "SFTP 错误：{error}"),
            Self::Local(error) => write!(f, "本地文件错误：{error}"),
            Self::AlreadyExists(name) => write!(f, "“{name}”已存在"),
            Self::UnsafeName(name) => write!(f, "服务器返回了不安全的文件名：{name}"),
            Self::NotAFile => write!(f, "不是普通文件"),
            Self::Changed => write!(f, "服务器上的文件已被修改或删除"),
            Self::Unfinished(error) => write!(f, "{error}。服务器上的文件可能不完整"),
            Self::NotText => write!(f, "不是文本文件"),
            Self::Cancelled => write!(f, "已取消"),
        }
    }
}

impl std::error::Error for FileError {}

impl From<SftpError> for FileError {
    fn from(error: SftpError) -> Self {
        Self::Remote(error)
    }
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Local(error)
    }
}

type Result<T> = std::result::Result<T, FileError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
    /// A link, and whether it leads to a directory.
    Link { directory: bool },
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: RemotePath,
    pub path: RemotePath,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<u32>,
    pub permissions: Option<u32>,
    pub owner: Option<Owner>,
}

impl Entry {
    pub fn is_directory(&self) -> bool {
        matches!(self.kind, EntryKind::Directory | EntryKind::Link { directory: true })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

/// What a finished transfer left out: links to folders, sockets and devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub skipped: usize,
}

#[derive(Clone)]
pub struct RemoteFiles {
    sftp: Arc<SftpSession>,
    /// For listing folders, see `listing`.
    lister: Arc<RawSftpSession>,
    slots: Slots,
}

impl Session {
    pub async fn open_files(&self) -> std::result::Result<RemoteFiles, ConnectError> {
        // A slow answer is no reason to fail before the connection itself is
        // given up.
        let config = Config { request_timeout_secs: PATIENCE.as_secs(), ..Config::default() };
        let failed = |error| ConnectError::Ssh(russh::Error::IO(io::Error::other(error)));
        let (stream, lister) = tokio::try_join!(self.sftp_stream(), self.sftp_stream())?;
        let lister = RawSftpSession::new_with_config(lister, config.clone());
        let (sftp, _) =
            tokio::try_join!(SftpSession::new_with_config(stream, config), lister.init())
                .map_err(failed)?;
        Ok(RemoteFiles { sftp: Arc::new(sftp), lister: Arc::new(lister), slots: Slots::new() })
    }

    async fn sftp_stream(&self) -> std::result::Result<ChannelStream<Msg>, ConnectError> {
        let channel = self.handle.channel_open_session().await?;
        channel.request_subsystem(true, "sftp").await?;
        Ok(channel.into_stream())
    }
}

struct Step {
    remote: RemotePath,
    local: PathBuf,
    /// `None` for a folder.
    size: Option<u64>,
}

impl RemoteFiles {
    pub async fn home(&self) -> Result<RemotePath> {
        Ok(self.sftp.canonicalize(".").await?)
    }

    pub async fn canonicalize(&self, path: RemotePath) -> Result<RemotePath> {
        Ok(self.sftp.canonicalize(path).await?)
    }

    /// Folders first, then by name.
    pub async fn list(&self, folder: RemotePath) -> Result<Vec<Entry>> {
        let items = listing::read_folder(&self.lister, folder.clone()).await?;
        // Every link costs a round trip, so they are looked up side by side.
        let mut entries: Vec<Entry> = stream::iter(items)
            .map(|item| self.describe(&folder, item))
            .buffer_unordered(MAX_LINK_LOOKUPS)
            .collect()
            .await;
        entries.sort_by_cached_key(|entry| {
            let name = entry.name.to_string_lossy().to_lowercase();
            (!entry.is_directory(), name, entry.name.clone())
        });
        Ok(entries)
    }

    async fn describe(&self, folder: &RemotePath, item: File) -> Entry {
        let owner = listing::owner(&item);
        let File { filename: name, attrs: metadata, .. } = item;
        let path = folder.join(name.clone());
        let kind = match metadata.file_type() {
            FileType::Dir => EntryKind::Directory,
            FileType::File => EntryKind::File,
            // A broken link is still listed, as a link to nothing.
            FileType::Symlink => EntryKind::Link {
                directory: self
                    .sftp
                    .metadata(path.clone())
                    .await
                    .is_ok_and(|target| target.file_type() == FileType::Dir),
            },
            FileType::Other => EntryKind::Other,
        };
        Entry {
            name,
            path,
            kind,
            size: metadata.size.unwrap_or(0),
            modified: metadata.mtime,
            permissions: metadata.permissions,
            owner,
        }
    }

    pub async fn exists(&self, path: RemotePath) -> Result<bool> {
        Ok(self.lookup(path).await?.is_some())
    }

    pub async fn create_folder(&self, path: RemotePath) -> Result<()> {
        self.refuse_existing(&path).await?;
        Ok(self.sftp.create_dir(path).await?)
    }

    pub async fn rename(&self, from: RemotePath, to: RemotePath) -> Result<()> {
        // Some servers replace the target without asking.
        self.refuse_existing(&to).await?;
        Ok(self.sftp.rename(from, to).await?)
    }

    /// Deletes a file, or a folder with everything in it. Links are removed, not
    /// followed.
    pub async fn remove(&self, path: RemotePath) -> Result<()> {
        if self.sftp.symlink_metadata(path.clone()).await?.file_type() != FileType::Dir {
            return Ok(self.sftp.remove_file(path).await?);
        }
        let mut folders = vec![path];
        let mut visited = 0;
        while visited < folders.len() {
            for item in self.sftp.read_dir(folders[visited].clone()).await? {
                let path = folders[visited].join(item.file_name());
                match item.file_type() {
                    FileType::Dir => folders.push(path),
                    _ => self.sftp.remove_file(path).await?,
                }
            }
            visited += 1;
        }
        for folder in folders.into_iter().rev() {
            self.sftp.remove_dir(folder).await?;
        }
        Ok(())
    }

    /// Downloads a file or folder into `folder`. Existing files are overwritten
    /// and existing folders are merged into. Returns where it ended up.
    pub async fn download(
        &self,
        source: RemotePath,
        folder: PathBuf,
        progress: watch::Sender<Progress>,
    ) -> Result<(PathBuf, Summary)> {
        let metadata = self.sftp.metadata(source.clone()).await?;
        let target = folder.join(local_name(file_name(&source))?);
        let (steps, summary) = self.plan_download(source, &target, &metadata).await?;
        let (folders, items) = split(steps, &progress);
        for folder in folders {
            match fs::create_dir(&folder.local).await {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && folder.local.is_dir() => {}
                created => created?,
            }
        }
        let jobs = items.into_iter().map(|step| self.clone().download_file(step, progress.clone()));
        self.slots.run(jobs).await?;
        Ok((target, summary))
    }

    async fn download_file(self, step: Step, progress: watch::Sender<Progress>) -> Result<()> {
        let remote = self.sftp.open(step.remote).await?;
        // Written beside the target and renamed, so a file with the final
        // name is always complete and an old one survives a failure.
        let part = PartFile::new(&step.local);
        // Not in the background: when another file fails just then, the part
        // file would be created after it was cleaned up.
        let local = fs::File::from_std(std::fs::File::create_new(&part.path)?);
        copy(remote, local, &progress).await?;
        Ok(fs::rename(&part.path, &step.local).await?)
    }

    async fn plan_download(
        &self,
        source: RemotePath,
        target: &Path,
        metadata: &Metadata,
    ) -> Result<(Vec<Step>, Summary)> {
        let mut skipped = 0;
        if metadata.file_type() != FileType::Dir {
            let size = Some(metadata.size.unwrap_or(0));
            let step = Step { remote: source, local: target.to_owned(), size };
            return Ok((vec![step], Summary { skipped }));
        }
        let mut steps = vec![Step { remote: source, local: target.to_owned(), size: None }];
        let mut visited = 0;
        while visited < steps.len() {
            if steps[visited].size.is_some() {
                visited += 1;
                continue;
            }
            let (remote, local) = (steps[visited].remote.clone(), steps[visited].local.clone());
            // Sorted, so that the same folder gets the same local names next time.
            let mut items: Vec<DirEntry> = self.sftp.read_dir(remote.clone()).await?.collect();
            items.sort_by_cached_key(DirEntry::file_name);
            let mut names = LocalNames::default();
            for item in items {
                let path = remote.join(item.file_name());
                let local = local.join(names.claim(item.file_name())?);
                let mut metadata = item.metadata();
                let is_link = metadata.file_type() == FileType::Symlink;
                if is_link {
                    match self.sftp.metadata(path.clone()).await {
                        Ok(target) => metadata = target,
                        Err(_) => {
                            skipped += 1;
                            continue;
                        }
                    }
                }
                match metadata.file_type() {
                    FileType::File => {
                        let size = Some(metadata.size.unwrap_or(0));
                        steps.push(Step { remote: path, local, size });
                    }
                    // Following a link to a folder could go round in circles.
                    FileType::Dir if !is_link => {
                        steps.push(Step { remote: path, local, size: None });
                    }
                    _ => skipped += 1,
                }
            }
            visited += 1;
        }
        Ok((steps, Summary { skipped }))
    }

    /// Uploads a file or folder into `folder`. Existing files are overwritten
    /// and existing folders are merged into.
    pub async fn upload(
        &self,
        source: PathBuf,
        folder: RemotePath,
        progress: watch::Sender<Progress>,
    ) -> Result<Summary> {
        let name = source.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "source has no file name")
        })?;
        let target = folder.join(name.as_encoded_bytes());
        let (steps, summary) = plan_upload(source, target).await?;
        let (folders, items) = split(steps, &progress);
        for folder in folders {
            if self.lookup(folder.remote.clone()).await?.is_none() {
                self.sftp.create_dir(folder.remote).await?;
            }
        }
        let jobs = items.into_iter().map(|step| self.clone().upload_file(step, progress.clone()));
        self.slots.run(jobs).await?;
        Ok(summary)
    }

    async fn upload_file(self, step: Step, progress: watch::Sender<Progress>) -> Result<()> {
        let is_new = self.lookup(step.remote.clone()).await?.is_none();
        let local = fs::File::open(&step.local).await?;
        let mode = upload_mode(&local.metadata().await?);
        let mut attributes = FileAttributes::empty();
        if is_new {
            attributes.permissions = mode;
        }
        // Before opening: the server may create the file and the answer be lost.
        let unfinished =
            UnfinishedUpload { files: self.clone(), path: is_new.then(|| step.remote.clone()) };
        // Writing in place keeps the owner and mode of a replaced file.
        let flags = OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE;
        let remote =
            self.sftp.open_with_flags_and_attributes(step.remote, flags, attributes).await?;
        copy(local, remote, &progress).await?;
        unfinished.finish();
        Ok(())
    }

    async fn refuse_existing(&self, path: &RemotePath) -> Result<()> {
        if self.lookup(path.clone()).await?.is_some() {
            return Err(FileError::AlreadyExists(file_name(path).to_string_lossy().into_owned()));
        }
        Ok(())
    }

    async fn lookup(&self, path: RemotePath) -> Result<Option<Metadata>> {
        match self.sftp.symlink_metadata(path).await {
            Ok(metadata) => Ok(Some(metadata)),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

async fn plan_upload(source: PathBuf, target: RemotePath) -> Result<(Vec<Step>, Summary)> {
    let mut skipped = 0;
    let metadata = fs::metadata(&source).await?;
    let size = metadata.is_file().then_some(metadata.len());
    let mut steps = vec![Step { remote: target, local: source, size }];
    let mut visited = 0;
    while visited < steps.len() {
        if steps[visited].size.is_none() {
            let (remote, local) = (steps[visited].remote.clone(), steps[visited].local.clone());
            let mut items = fs::read_dir(&local).await?;
            while let Some(item) = items.next_entry().await? {
                let is_link = item.file_type().await?.is_symlink();
                let Ok(metadata) = fs::metadata(item.path()).await else {
                    skipped += 1;
                    continue;
                };
                if !metadata.is_file() && (is_link || !metadata.is_dir()) {
                    skipped += 1;
                    continue;
                }
                steps.push(Step {
                    remote: remote.join(item.file_name().as_encoded_bytes()),
                    local: item.path(),
                    size: metadata.is_file().then_some(metadata.len()),
                });
            }
        }
        visited += 1;
    }
    Ok((steps, Summary { skipped }))
}

/// Folders, each after the one it is in, and files. The files' sizes are the total.
fn split(steps: Vec<Step>, progress: &watch::Sender<Progress>) -> (Vec<Step>, Vec<Step>) {
    let total = steps.iter().filter_map(|step| step.size).sum();
    progress.send_replace(Progress { done: 0, total });
    steps.into_iter().partition(|step| step.size.is_none())
}

async fn copy(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    progress: &watch::Sender<Progress>,
) -> Result<()> {
    let mut buffer = vec![0; COPY_BUFFER];
    loop {
        let read = from.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        to.write_all(&buffer[..read]).await?;
        // Other files of the same transfer count along.
        progress.send_modify(|progress| progress.done += read as u64);
    }
    to.flush().await?;
    // For a remote file this is where late write errors show up.
    Ok(to.shutdown().await?)
}

/// A download in progress; removed again unless it was renamed into place.
struct PartFile {
    path: PathBuf,
}

impl PartFile {
    fn new(target: &Path) -> Self {
        // The same file can be downloading twice at once.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut name = target.as_os_str().to_owned();
        name.push(format!(".{}-{number}.{PART_SUFFIX}", std::process::id()));
        Self { path: name.into() }
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        // Already renamed when the download succeeded.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Removes a file we created on the server if its upload did not finish.
struct UnfinishedUpload {
    files: RemoteFiles,
    path: Option<RemotePath>,
}

impl UnfinishedUpload {
    fn finish(mut self) {
        self.path = None;
    }
}

impl Drop for UnfinishedUpload {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let files = self.files.clone();
            // Best effort: the connection may be what failed.
            super::runtime().spawn(async move { files.sftp.remove_file(path).await });
        }
    }
}

pub fn file_name(path: &[u8]) -> RemotePath {
    let trimmed = path.strip_suffix(b"/").unwrap_or(path);
    let start = trimmed.iter().rposition(|byte| *byte == b'/').map_or(0, |slash| slash + 1);
    RemotePath::from(&trimmed[start..])
}

pub fn parent(path: &RemotePath) -> Option<RemotePath> {
    let trimmed = path.strip_suffix(b"/").unwrap_or(path);
    let slash = trimmed.iter().rposition(|byte| *byte == b'/')?;
    Some(RemotePath::from(&trimmed[..slash.max(1)]))
}

/// Mode of a new file on the server. Windows has none to pass on; the server's
/// default applies then.
#[cfg(unix)]
fn upload_mode(metadata: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt as _;
    Some(metadata.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn upload_mode(_: &std::fs::Metadata) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_like_posix() {
        let path = RemotePath::from("/var/log/syslog");
        assert_eq!(file_name(&path), "syslog");
        assert_eq!(parent(&path), Some("/var/log".into()));
        assert_eq!(parent(&"/var".into()), Some("/".into()));
        assert_eq!(file_name(b"/var/log/"), "log");
    }

    #[test]
    fn downloads_of_the_same_file_do_not_share_a_part_file() {
        let target = Path::new("/nowhere/a.txt");
        assert_ne!(PartFile::new(target).path, PartFile::new(target).path);
    }
}
