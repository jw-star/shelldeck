//! Connections and preferences in one file, to take to another computer.
//!
//! The saved passwords come along, encrypted as they are here, which lets any
//! copy of the program read them. With a password for the file, all of it is
//! encrypted, and nobody can read anything without that password.

mod merge;

use std::{collections::{BTreeMap, HashSet}, fmt, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    files,
    preferences::Preferences,
    seal::{SealError, Sealed},
    ssh::client::Secret,
    store::{Book, Profile},
};

pub use merge::{Merged, merge};

/// Of the format. Older programs refuse newer files.
const VERSION: u32 = 1;
/// Far more than thousands of connections need.
const LARGEST: u64 = 16 * 1024 * 1024;
pub const SHORTEST_PASSWORD: usize = 8;
/// What is encrypted, for `Sealed`.
const WHOLE: &str = "shelldeck-backup-1";
const LOGIN: &str = "shelldeck-backup-login";
const PROXY: &str = "shelldeck-backup-proxy";

/// The passwords of one connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Secrets {
    pub login: Option<Secret>,
    pub proxy: Option<Secret>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backup {
    pub book: Book,
    pub theme: Option<String>,
    /// `None` if they were left out, and the theme with them.
    pub preferences: Option<Preferences>,
    /// By the id of the connection.
    pub secrets: BTreeMap<String, Secrets>,
}

/// These connections with their groups. A group without any connection only
/// belongs to all of them.
pub fn pick(book: &Book, ids: &HashSet<String>) -> Book {
    let profiles: Vec<Profile> =
        book.profiles.iter().filter(|profile| ids.contains(&profile.id)).cloned().collect();
    if profiles.len() == book.profiles.len() {
        return book.clone();
    }
    let is_used = |group: &&String| profiles.iter().any(|profile| profile.group == **group);
    let groups = book.groups.iter().filter(is_used).cloned().collect();
    Book { groups, profiles }
}

/// What a file holds.
#[derive(Debug)]
pub enum Contents {
    Open(Box<Backup>),
    /// Needs the password it was exported with.
    Sealed(Sealed),
}

#[derive(Debug, PartialEq, Eq)]
pub enum BackupError {
    NotABackup,
    TooNew,
    Damaged(&'static str),
    WrongPassword,
    File(String),
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotABackup => f.write_str("这不是 ShellDeck 导出的配置文件"),
            Self::TooNew => f.write_str("这个文件来自更新版本的 ShellDeck，请先更新程序"),
            Self::Damaged(what) => write!(f, "文件内容有问题：{what}"),
            Self::WrongPassword => f.write_str("密码不对，或者文件已损坏"),
            Self::File(error) => f.write_str(error),
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        Self::File(error.to_string())
    }
}

impl From<SealError> for BackupError {
    fn from(error: SealError) -> Self {
        match error {
            SealError::Failed => Self::File(error.to_string()),
            SealError::Malformed => Self::Damaged("格式不正确"),
            SealError::Mismatch => Self::Damaged("密码无法解密"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    /// Tells the file from others, and the version of the format.
    shelldeck_backup: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content: Option<Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<Sealed>,
}

#[derive(Serialize, Deserialize)]
struct Content {
    connections: Book,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferences: Option<Preferences>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    passwords: BTreeMap<String, Passwords>,
}

#[derive(Serialize, Deserialize)]
struct Passwords {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<Sealed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy: Option<Sealed>,
}

impl Content {
    fn new(backup: &Backup) -> Result<Self, SealError> {
        let seal = |secret: &Option<Secret>, purpose| {
            let secret = secret.as_ref();
            secret.map(|secret| Sealed::built_in(secret.expose().as_bytes(), purpose)).transpose()
        };
        let passwords = backup.secrets.iter().map(|(id, secrets)| {
            let (login, proxy) = (seal(&secrets.login, LOGIN)?, seal(&secrets.proxy, PROXY)?);
            Ok((id.clone(), Passwords { login, proxy }))
        });
        Ok(Self {
            connections: backup.book.clone(),
            theme: backup.theme.clone(),
            // A folder of this computer.
            preferences: backup
                .preferences
                .clone()
                .map(|preferences| Preferences { download_folder: None, ..preferences }),
            passwords: passwords.collect::<Result<_, _>>()?,
        })
    }

    fn check(self) -> Result<Backup, BackupError> {
        self.connections.profiles.iter().try_for_each(check)?;
        let open = |sealed: Option<Sealed>, purpose| {
            let Some(sealed) = sealed else { return Ok(None) };
            let text = String::from_utf8(sealed.open_built_in(purpose)?);
            text.map(|text| Some(Secret::new(text))).map_err(|_| BackupError::Damaged("密码无法解密"))
        };
        let secrets = self.passwords.into_iter().map(|(id, passwords)| {
            let (login, proxy) = (open(passwords.login, LOGIN)?, open(passwords.proxy, PROXY)?);
            Ok((id, Secrets { login, proxy }))
        });
        Ok(Backup {
            secrets: secrets.collect::<Result<_, BackupError>>()?,
            book: self.connections,
            theme: self.theme,
            preferences: self.preferences,
        })
    }
}

/// The file may have been edited, or made by someone else.
fn check(profile: &Profile) -> Result<(), BackupError> {
    // Names a saved password, and must not lead to another one.
    let is_id = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    if profile.id.is_empty() || !profile.id.chars().all(is_id) {
        return Err(BackupError::Damaged("连接的编号不正确"));
    }
    if profile.host.is_empty() || profile.host.contains(char::is_whitespace) || profile.port == 0 {
        return Err(BackupError::Damaged("连接的地址不正确"));
    }
    if profile.user.is_empty() {
        return Err(BackupError::Damaged("连接缺少用户名"));
    }
    Ok(())
}

/// With a password for the file this takes a moment, by design.
pub fn write(path: &Path, backup: &Backup, password: Option<&Secret>) -> Result<(), BackupError> {
    let content = Content::new(backup)?;
    let file = match password {
        Some(password) => {
            let content = serde_json::to_vec(&content).map_err(io::Error::from)?;
            let sealed = Sealed::with_password(&content, WHOLE, password)?;
            File { shelldeck_backup: VERSION, content: None, sealed: Some(sealed) }
        }
        None => File { shelldeck_backup: VERSION, content: Some(content), sealed: None },
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(io::Error::from)?;
    Ok(files::write_private(path, &bytes)?)
}

pub fn read(path: &Path) -> Result<Contents, BackupError> {
    if fs::metadata(path)?.len() > LARGEST {
        return Err(BackupError::NotABackup);
    }
    parse(&fs::read(path)?)
}

fn parse(bytes: &[u8]) -> Result<Contents, BackupError> {
    /// All that every version has.
    #[derive(Deserialize)]
    struct Mark {
        shelldeck_backup: u32,
    }
    let mark: Mark = serde_json::from_slice(bytes).map_err(|_| BackupError::NotABackup)?;
    if mark.shelldeck_backup > VERSION {
        return Err(BackupError::TooNew);
    }
    let file: File = serde_json::from_slice(bytes).map_err(|_| BackupError::Damaged("格式不正确"))?;
    match (file.content, file.sealed) {
        (_, Some(sealed)) => Ok(Contents::Sealed(sealed)),
        (Some(content), None) => Ok(Contents::Open(Box::new(content.check()?))),
        (None, None) => Err(BackupError::Damaged("没有内容")),
    }
}

/// Takes a moment, by design.
pub fn unseal(sealed: &Sealed, password: &Secret) -> Result<Backup, BackupError> {
    let bytes = sealed.open_with_password(WHOLE, password).map_err(|error| match error {
        SealError::Mismatch => BackupError::WrongPassword,
        error => error.into(),
    })?;
    let content: Content =
        serde_json::from_slice(&bytes).map_err(|_| BackupError::Damaged("格式不正确"))?;
    content.check()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn profile(id: &str, host: &str) -> Profile {
        Profile {
            id: id.into(),
            name: String::new(),
            group: "生产".into(),
            host: host.into(),
            port: 22,
            user: "root".into(),
            key_file: None,
            proxy: None,
            note: "第一行\n第二行".into(),
        }
    }

    fn backup() -> Backup {
        let secrets = Secrets { login: Some(Secret::new("hunter2-密码")), proxy: None };
        Backup {
            book: Book::default().with_group("空的").with_profile(profile("a-1", "db.internal")),
            theme: Some("nord".into()),
            preferences: Some(Preferences { font_size: 17, ..Preferences::default() }),
            secrets: BTreeMap::from([("a-1".to_owned(), secrets)]),
        }
    }

    fn written(password: Option<&Secret>) -> Vec<u8> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.json");
        write(&path, &backup(), password).unwrap();
        fs::read(path).unwrap()
    }

    #[test]
    fn a_file_has_everything_and_passwords_are_not_plain_to_see() {
        let bytes = written(None);
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("db.internal") && !text.contains("hunter2"));
        let Contents::Open(read) = parse(&bytes).unwrap() else { panic!("sealed") };
        assert_eq!(*read, backup());
    }

    #[test]
    fn with_a_password_nothing_can_be_read_without_it() {
        let password = Secret::new("correct horse");
        let bytes = written(Some(&password));
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("hunter2") && !text.contains("db.internal") && !text.contains("root"));
        let Contents::Sealed(sealed) = parse(&bytes).unwrap() else { panic!("open") };
        assert_eq!(unseal(&sealed, &password).unwrap(), backup());
        assert_eq!(unseal(&sealed, &Secret::new("wrong horse")), Err(BackupError::WrongPassword));
    }

    #[test]
    fn a_folder_of_this_computer_stays_here() {
        let folder = Some("/Users/me/Downloads".into());
        let preferences = Preferences { download_folder: folder, ..Preferences::default() };
        let content = Content::new(&Backup { preferences: Some(preferences), ..backup() }).unwrap();
        assert_eq!(content.preferences.unwrap().download_folder, None);
    }

    #[test]
    fn preferences_left_out_are_not_taken_for_the_usual_ones() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.json");
        let without = Backup { theme: None, preferences: None, ..backup() };
        write(&path, &without, None).unwrap();
        let Contents::Open(read) = read(&path).unwrap() else { panic!("sealed") };
        assert_eq!(*read, without);
    }

    #[test]
    fn only_the_chosen_connections_and_their_groups_are_picked() {
        let test = Profile { group: "测试".into(), ..profile("b", "two") };
        let book = Book::default().with_group("空的").with_profile(profile("a", "one")).with_profile(test);
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<HashSet<_>>();
        let picked = pick(&book, &ids(&["b"]));
        assert_eq!(picked.groups, ["测试"]);
        assert_eq!(picked.profiles, book.profiles[1..]);
        assert_eq!(pick(&book, &ids(&[])), Book::default());
        assert_eq!(pick(&book, &ids(&["a", "b"])), book);
    }

    #[test]
    fn other_files_are_refused() {
        assert_eq!(parse(b"hello").unwrap_err(), BackupError::NotABackup);
        assert_eq!(parse(br#"{"profiles":[]}"#).unwrap_err(), BackupError::NotABackup);
        let newer = br#"{"shelldeck_backup":2,"content":"?"}"#;
        assert_eq!(parse(newer).unwrap_err(), BackupError::TooNew);
        let empty = parse(br#"{"shelldeck_backup":1}"#).unwrap_err();
        assert_eq!(empty, BackupError::Damaged("没有内容"));
    }

    #[test]
    fn connections_that_make_no_sense_are_refused() {
        assert!(check(&profile("a-1", "h")).is_ok());
        // It would lead to the proxy password of another connection.
        assert!(check(&profile("a-1/proxy", "h")).is_err());
        assert!(check(&profile("", "h")).is_err());
        assert!(check(&profile("a", "")).is_err());
        assert!(check(&profile("a", "h x")).is_err());
        assert!(check(&Profile { port: 0, ..profile("a", "h") }).is_err());
        assert!(check(&Profile { user: String::new(), ..profile("a", "h") }).is_err());
    }
}
