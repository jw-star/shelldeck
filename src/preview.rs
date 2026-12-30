//! Finds out whether a remote file is text, from its bytes rather than its
//! name, and prepares it for showing. Nothing here touches the disk.

mod language;
mod text;

use crate::ssh::sftp::{FileError, RemoteFiles, RemotePath, file_name};
pub use language::{language, language_name};
pub use text::{Format, Text, indentation};

/// Of a longer text only a part is read at first.
pub const TEXT_LIMIT: u64 = 2 * 1024 * 1024;
/// Up to here all of it is read when asked for, and can be edited.
pub const EDIT_LIMIT: u64 = 10 * 1024 * 1024;
/// Enough to tell what a file is.
const HEAD: u64 = 8 * 1024;

/// How much of a long text to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// Up to [`TEXT_LIMIT`].
    Glance,
    /// All of it, unless it is longer than [`EDIT_LIMIT`].
    Whole,
}

/// Which part of a long text is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    All,
    Start,
    End,
}

#[derive(Debug)]
pub struct Preview {
    pub size: u64,
    pub text: Text,
    pub part: Part,
    /// What the text was made of, to tell later whether the file has changed.
    pub bytes: Vec<u8>,
}

/// Fails with [`FileError::NotText`] for anything else.
pub async fn load(files: RemoteFiles, path: RemotePath, extent: Extent) -> Result<Preview, FileError> {
    let name = file_name(&path).to_string_lossy().into_owned();
    let mut file = files.read(path).await?;
    let size = file.size;
    if !text::is_text(&file.part(0, HEAD).await?) {
        return Err(FileError::NotText);
    }
    if extent == Extent::Whole && size <= EDIT_LIMIT {
        let bytes = file.part(0, EDIT_LIMIT + 1).await?;
        // It may have grown meanwhile.
        if bytes.len() as u64 <= EDIT_LIMIT {
            return finish(size, Part::All, bytes);
        }
    }
    let is_end = size > TEXT_LIMIT && text::is_log(&name);
    let start = if is_end { size - TEXT_LIMIT } else { 0 };
    // One more byte tells whether there is more.
    let mut bytes = file.part(start, TEXT_LIMIT + 1).await?;
    let part = match (is_end, bytes.len() as u64 > TEXT_LIMIT) {
        (true, _) => Part::End,
        (false, true) => Part::Start,
        (false, false) => Part::All,
    };
    bytes.truncate(TEXT_LIMIT as usize);
    finish(size, part, bytes)
}

fn finish(size: u64, part: Part, bytes: Vec<u8>) -> Result<Preview, FileError> {
    if !text::is_text(&bytes) {
        return Err(FileError::NotText);
    }
    let text = Text::decode(&bytes, part);
    Ok(Preview { size: size.max(bytes.len() as u64), text, part, bytes })
}

/// Fails unless the file looks like text.
pub async fn check_text(files: &RemoteFiles, path: RemotePath) -> Result<(), FileError> {
    let head = files.read(path).await?.part(0, HEAD).await?;
    if text::is_text(&head) { Ok(()) } else { Err(FileError::NotText) }
}

/// Files another program shows better. Only kinds that do not run anything by
/// being opened belong here.
pub fn is_document(name: &str) -> bool {
    const EXTENSIONS: [&str; 24] = [
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "epub",
        "mp4", "mov", "m4v", "mkv", "webm", "avi", "mp3", "m4a", "wav", "flac", "ogg", "aac",
    ];
    let name = name.to_lowercase();
    name.rsplit_once('.').is_some_and(|(_, extension)| EXTENSIONS.contains(&extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documents_are_handed_to_other_programs() {
        for name in ["a.pdf", "报告.DOCX", "x.tar.mp4"] {
            assert!(is_document(name), "{name}");
        }
        for name in ["pdf", "run.sh", "setup.exe", "a.app", "a.pdf.command", "a.docm", "a.html", "a.zip"] {
            assert!(!is_document(name), "{name}");
        }
    }
}
