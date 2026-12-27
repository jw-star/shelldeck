//! Reads parts of a remote file into memory, without a copy on disk.

use std::io::SeekFrom;

use russh_sftp::{client::fs::File, protocol::FileType};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};

use super::{FileError, RemoteFiles, RemotePath, Result, SftpError};

pub struct Reader {
    file: File,
    /// As the server states it. Files in `/proc` claim to be empty.
    pub size: u64,
}

impl RemoteFiles {
    /// Opens a file, or the file a link leads to.
    pub async fn read(&self, path: RemotePath) -> Result<Reader> {
        let metadata = self.sftp.metadata(path.clone()).await?;
        if metadata.file_type() != FileType::File {
            return Err(FileError::NotAFile);
        }
        let file = self.sftp.open(path).await?;
        Ok(Reader { file, size: metadata.size.unwrap_or(0) })
    }
}

impl Reader {
    /// Reads from `start` to the end of the file, but no more than `limit` bytes.
    pub async fn part(&mut self, start: u64, limit: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.file.seek(SeekFrom::Start(start)).await.map_err(remote)?;
        (&mut self.file).take(limit).read_to_end(&mut bytes).await.map_err(remote)?;
        Ok(bytes)
    }
}

fn remote(error: std::io::Error) -> FileError {
    FileError::Remote(SftpError::from(error))
}
