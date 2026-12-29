//! What is in a folder, with the names of the owners. The protocol has numbers
//! only; the names are in the line that servers format like `ls -l`, which
//! `SftpSession` drops.

use russh_sftp::{
    client::{RawSftpSession, error::Error as SftpError},
    protocol::{File, StatusCode},
};

use super::RemotePath;

/// Names, or numbers where the server has no name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub user: String,
    pub group: String,
}

pub(super) async fn read_folder(
    sftp: &RawSftpSession,
    folder: RemotePath,
) -> Result<Vec<File>, SftpError> {
    let handle = sftp.opendir(folder).await?.handle;
    let mut files = Vec::new();
    let end = loop {
        match sftp.readdir(handle.clone()).await {
            Ok(batch) => files.extend(batch.files),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    let closed = sftp.close(handle).await;
    end?;
    closed?;
    files.retain(|file| file.filename != "." && file.filename != "..");
    Ok(files)
}

pub(super) fn owner(file: &File) -> Option<Owner> {
    names(file).or_else(|| {
        Some(Owner { user: file.attrs.uid?.to_string(), group: file.attrs.gid?.to_string() })
    })
}

/// From `drwxr-xr-x 2 user group 4096 Dec 29 15:27 name`. The form is up to the
/// server, so it only counts with the size in the right place.
fn names(file: &File) -> Option<Owner> {
    let mut words = file.longname.split_whitespace().skip(2);
    let (user, group, size) = (words.next()?, words.next()?, words.next()?);
    let is_known_form = size.parse().ok() == Some(file.attrs.size?);
    is_known_form.then(|| Owner { user: user.into(), group: group.into() })
}

#[cfg(test)]
mod tests {
    use russh_sftp::protocol::FileAttributes;

    use super::*;

    fn owner_in(line: &str) -> Option<(String, String)> {
        let attrs = FileAttributes {
            size: Some(4096),
            uid: Some(1000),
            gid: Some(33),
            ..FileAttributes::default()
        };
        let file = File { filename: "a".into(), longname: line.into(), attrs };
        owner(&file).map(|owner| (owner.user, owner.group))
    }

    fn pair(user: &str, group: &str) -> Option<(String, String)> {
        Some((user.into(), group.into()))
    }

    #[test]
    fn names_come_from_the_line_of_the_server() {
        let line = "drwxr-xr-x    2 deploy   www-data     4096 Dec 29 15:27 a";
        assert_eq!(owner_in(line), pair("deploy", "www-data"));
        // OpenSSH does not know the number of links any more.
        let line = "drwxr-xr-x    ? root     root         4096 Dec 29 15:27 a";
        assert_eq!(owner_in(line), pair("root", "root"));
    }

    #[test]
    fn a_line_of_another_form_leaves_the_numbers() {
        assert_eq!(owner_in(""), pair("1000", "33"));
        assert_eq!(owner_in("a"), pair("1000", "33"));
        // Where the names end is anyone's guess.
        let line = "drwxr-xr-x    2 deploy   domain users     4096 Dec 29 15:27 a";
        assert_eq!(owner_in(line), pair("1000", "33"));
    }

    #[test]
    fn a_server_may_not_say() {
        assert_eq!(owner(&File { attrs: FileAttributes::default(), ..File::dummy("a") }), None);
    }
}
