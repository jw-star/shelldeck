//! Deleting, and changing permissions.

use std::time::{SystemTime, UNIX_EPOCH};

use russh_sftp::protocol::FileAttributes;

use super::{FileError, RemoteFiles, RemotePath, Result, parent};

/// The bits a mode has besides the kind of file.
const MODE: u32 = 0o7777;
/// A command line can only be so long.
const PATHS_PER_COMMAND: usize = 200;

impl RemoteFiles {
    /// Deletes files, and folders with everything in them, with the server's
    /// `rm`. Links are removed, not followed.
    pub async fn remove(&self, paths: Vec<RemotePath>) -> Result<()> {
        let Some(folder) = paths.first().and_then(parent) else {
            return Err(FileError::Refused("不能删除根目录".into()));
        };
        // A server can show SFTP other folders than the shell, under the same
        // names. Only where the shell finds this mark is it the same place.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let mark = folder.join(format!(".shelldeck-{}-{now}", std::process::id()));
        self.sftp.create_dir(mark.clone()).await?;
        let output = self.session.run_script(&script(&mark, &paths)).await;
        let result = match &output {
            Ok(output) => outcome(&String::from_utf8_lossy(output)),
            Err(error) => Err(FileError::Refused(error.to_string())),
        };
        if result.is_err() {
            // The shell has removed it already, if it got that far.
            let _ = self.sftp.remove_dir(mark).await;
        }
        result
    }

    /// The permissions of a file, or of what a link leads to.
    pub async fn mode(&self, path: RemotePath) -> Result<u32> {
        let mode = self.sftp.metadata(path).await?.permissions;
        mode.map(|mode| mode & MODE).ok_or_else(|| FileError::Refused("服务器没有给出权限".into()))
    }

    pub async fn set_mode(&self, path: RemotePath, mode: u32) -> Result<()> {
        let attributes = FileAttributes { permissions: Some(mode & MODE), ..FileAttributes::empty() };
        Ok(self.sftp.set_metadata(path, attributes).await?)
    }

    /// Whether the connection is gone.
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }
}

fn script(mark: &RemotePath, paths: &[RemotePath]) -> Vec<u8> {
    let mut script = b"rmdir -- ".to_vec();
    quote(mark, &mut script);
    script.extend(b" 2>/dev/null || { echo elsewhere; exit; }\n");
    for paths in paths.chunks(PATHS_PER_COMMAND) {
        script.extend(b"error=$(rm -rf --");
        for path in paths {
            script.push(b' ');
            quote(path, &mut script);
        }
        script.extend(b" 2>&1) || { printf 'refused %s\\n' \"$error\"; exit; }\n");
    }
    script.extend(b"echo removed\n");
    script
}

/// Names are bytes, and any but these mean nothing to the shell in quotes.
fn quote(path: &[u8], script: &mut Vec<u8>) {
    script.push(b'\'');
    for byte in path {
        match byte {
            b'\'' => script.extend(br"'\''"),
            byte => script.push(*byte),
        }
    }
    script.push(b'\'');
}

fn outcome(output: &str) -> Result<()> {
    let output = output.trim();
    let refused = |reason: &str| Err(FileError::Refused(reason.to_owned()));
    match output.strip_prefix("refused ") {
        // One line for every file it could not delete.
        Some(errors) => refused(errors.lines().next().unwrap_or_default()),
        None if output == "removed" => Ok(()),
        None if output == "elsewhere" => refused("服务器的命令行看不到这个目录，什么都没有删除"),
        None => refused("服务器没有执行 rm 命令，可能不允许运行命令"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_error_is_reported() {
        assert!(outcome("removed\n").is_ok());
        let error = outcome("refused rm: a: Permission denied\nrm: b: Permission denied\n");
        assert_eq!(error.unwrap_err().to_string(), "rm: a: Permission denied");
        for output in ["", "This service allows sftp connections only."] {
            assert!(outcome(output).unwrap_err().to_string().contains("不允许运行命令"));
        }
    }

    #[cfg(unix)]
    mod in_a_shell {
        use std::{fs, os::unix::ffi::OsStrExt as _, path::Path, process::Command};

        use super::*;

        fn run(mark: &Path, paths: &[&Path]) -> Result<()> {
            let remote = |path: &Path| RemotePath::from(path.as_os_str().as_bytes());
            let paths: Vec<_> = paths.iter().map(|path| remote(path)).collect();
            let script = String::from_utf8(script(&remote(mark), &paths)).unwrap();
            let output = Command::new("sh").args(["-c", &script]).output().unwrap();
            outcome(&String::from_utf8_lossy(&output.stdout))
        }

        #[test]
        fn odd_names_are_only_names() {
            let root = tempfile::tempdir().unwrap();
            let (mark, kept) = (root.path().join("mark"), root.path().join("kept"));
            fs::create_dir(&mark).unwrap();
            fs::write(&kept, "").unwrap();
            let names = ["-rf", "it's", "$(rm kept)", "*", "a b", "x\ny", "; rm kept #"];
            let paths = names.map(|name| root.path().join(name));
            paths.iter().for_each(|path| fs::write(path, "").unwrap());
            run(&mark, &paths.each_ref().map(|path| path.as_path())).unwrap();
            assert!(paths.iter().all(|path| !path.exists()) && kept.exists() && !mark.exists());
        }

        #[test]
        fn nothing_is_deleted_where_the_mark_is_missing() {
            let root = tempfile::tempdir().unwrap();
            let kept = root.path().join("kept");
            fs::write(&kept, "").unwrap();
            assert!(run(&root.path().join("mark"), &[&kept]).is_err());
            assert!(kept.exists());
        }
    }
}
