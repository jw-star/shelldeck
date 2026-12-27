//! Where ShellDeck keeps its files, and how it writes them.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

/// Overrides the data directory, for tests and side-by-side setups.
pub const DATA_DIR_VARIABLE: &str = "SHELLDECK_DATA_DIR";

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_DIR_VARIABLE).filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    // `~/Library/Application Support` or `%APPDATA%`
    dirs::config_dir().unwrap_or_else(home_dir).join("ShellDeck")
}

pub fn downloads_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| home_dir().join("Downloads"))
}

/// A new folder only the user can read. The system clears it away in time:
/// another program may still have the file in it open when ShellDeck quits.
pub fn temporary_folder() -> io::Result<PathBuf> {
    let mut folder = tempfile::Builder::new();
    folder.prefix("shelldeck-");
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    Ok(folder.tempdir()?.keep())
}

/// Opens a file in the system's text editor. Never by its type: opening a
/// script that way could run it.
pub fn open_in_editor(path: &Path) -> io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-t");
        open
    } else {
        Command::new("notepad.exe")
    };
    let mut editor = command.arg(path).spawn()?;
    // Collects the exit status, which would linger otherwise.
    std::thread::spawn(move || editor.wait());
    Ok(())
}

pub fn home_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Keeps other users out. On Windows the user's own folder does that already.
#[cfg(unix)]
fn private(folder: &mut fs::DirBuilder, file: &mut fs::OpenOptions) {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    folder.mode(0o700);
    file.mode(0o600);
}

#[cfg(not(unix))]
fn private(_: &mut fs::DirBuilder, _: &mut fs::OpenOptions) {}

/// Replaces `path` in one step with a file only the user can read.
pub fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let (mut folder, mut file) = (fs::DirBuilder::new(), fs::OpenOptions::new());
    private(&mut folder, &mut file);
    folder.recursive(true).create(parent)?;
    let temporary = path.with_extension(format!("tmp{}", std::process::id()));
    let result = file
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(contents)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn temporary_folders_keep_other_users_out() {
        let folder = temporary_folder().unwrap();
        let mode = fs::metadata(&folder).unwrap().permissions().mode();
        fs::remove_dir(&folder).unwrap();
        assert_eq!(mode & 0o777, 0o700);
    }
}
