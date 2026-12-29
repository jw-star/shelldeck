//! Writes an edited file back without losing anyone's work.

use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::AsyncWriteExt as _;

use super::{FileError, RemoteFiles, RemotePath, Result, SftpError};

/// A longer file is not kept for putting it back.
pub const RESTORE_LIMIT: u64 = 16 * 1024 * 1024;

impl RemoteFiles {
    /// Replaces what is in a file. With `expected` only if that is still in it,
    /// and [`FileError::Changed`] otherwise.
    pub async fn replace(&self, path: RemotePath, expected: Option<Vec<u8>>, bytes: Vec<u8>) -> Result<()> {
        let current = match self.read(path.clone()).await {
            Ok(mut file) => Some(file.part(0, RESTORE_LIMIT + 1).await?),
            Err(FileError::Remote(SftpError::Status(status)))
                if status.status_code == StatusCode::NoSuchFile => None,
            Err(error) => return Err(error),
        };
        if expected.is_some() && current != expected {
            return Err(FileError::Changed);
        }
        // In place, which keeps the owner, the mode and links to the file.
        let flags = OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE;
        let open = || {
            self.sftp.open_with_flags_and_attributes(path.clone(), flags, FileAttributes::empty())
        };
        // Refused here, the file is as it was.
        let file = open().await?;
        let Err(error) = write(file, &bytes).await else {
            return Ok(());
        };
        // A full disk has room for what was there before.
        let previous = current.filter(|previous| previous.len() as u64 <= RESTORE_LIMIT);
        if let Some(previous) = previous
            && let Ok(file) = open().await
            && write(file, &previous).await.is_ok()
        {
            return Err(error);
        }
        Err(FileError::Unfinished(Box::new(error)))
    }
}

async fn write(mut file: russh_sftp::client::fs::File, bytes: &[u8]) -> Result<()> {
    let remote = |error: std::io::Error| FileError::Remote(SftpError::from(error));
    file.write_all(bytes).await.map_err(remote)?;
    file.flush().await.map_err(remote)?;
    // Late write errors show up here.
    file.shutdown().await.map_err(remote)
}
