//! Saved connections. The file never holds a password; see `secrets`.

use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    files,
    ssh::{
        AuthMethod, Target,
        proxy::{Proxy, ProxyServer},
    },
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Empty for connections outside any group.
    #[serde(default)]
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Private key to log in with; a password otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyServer>,
    /// Whatever the user wants to remember about it, in any number of lines.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Profile {
    pub fn title(&self) -> &str {
        if self.name.is_empty() { &self.host } else { &self.name }
    }

    /// Whether a saved password for one of them may be used for the other.
    pub fn has_same_login(&self, other: &Self) -> bool {
        (&self.host, self.port, &self.user, &self.key_file)
            == (&other.host, other.port, &other.user, &other.key_file)
    }

    /// Without passwords; those come from `secrets`.
    pub fn target(&self) -> Target {
        Target {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            auth: match &self.key_file {
                Some(path) => AuthMethod::KeyFile(path.clone()),
                None => AuthMethod::Password,
            },
            secret: None,
            proxy: self.proxy.clone().map(|server| Proxy { server, password: None }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

impl Book {
    /// Adds the profile, or replaces the one with the same id.
    pub fn with_profile(&self, profile: Profile) -> Self {
        let mut book = self.with_group(&profile.group);
        match book.profiles.iter_mut().find(|saved| saved.id == profile.id) {
            Some(saved) => *saved = profile,
            None => book.profiles.push(profile),
        }
        book
    }

    pub fn without_profile(&self, id: &str) -> Self {
        let profiles = self.profiles.iter().filter(|profile| profile.id != id).cloned().collect();
        Self { groups: self.groups.clone(), profiles }
    }

    pub fn with_group(&self, name: &str) -> Self {
        let mut book = self.clone();
        if !name.is_empty() && !book.groups.iter().any(|group| group == name) {
            book.groups.push(name.to_owned());
        }
        book
    }

    /// Renaming onto another group merges the two.
    pub fn with_renamed_group(&self, from: &str, to: &str) -> Self {
        let rename = |group: &String| if group == from { to.to_owned() } else { group.clone() };
        let mut groups: Vec<String> = Vec::new();
        for group in self.groups.iter().map(rename) {
            if !group.is_empty() && !groups.contains(&group) {
                groups.push(group);
            }
        }
        let profiles = self
            .profiles
            .iter()
            .map(|profile| Profile { group: rename(&profile.group), ..profile.clone() })
            .collect();
        Self { groups, profiles }
    }

    /// Removes the group; its connections stay, ungrouped.
    pub fn without_group(&self, name: &str) -> Self {
        self.with_renamed_group(name, "")
    }

    pub fn in_group<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a Profile> {
        self.profiles.iter().filter(move |profile| profile.group == group)
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// A damaged file is an error, so that saving cannot wipe it.
    pub fn load(&self) -> io::Result<Book> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Book::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, book: &Book) -> io::Result<()> {
        files::write_private(&self.path, &serde_json::to_vec_pretty(book)?)
    }
}

pub fn new_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{nanos:x}-{:x}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, group: &str) -> Profile {
        Profile {
            id: id.into(),
            name: id.to_uppercase(),
            group: group.into(),
            host: "h".into(),
            port: 22,
            user: "root".into(),
            key_file: None,
            proxy: None,
            note: String::new(),
        }
    }

    #[test]
    fn saving_and_loading_round_trips_privately() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("sub/connections.json"));
        assert_eq!(store.load().unwrap(), Book::default());
        let book = Book::default().with_profile(profile("a", "生产"));
        store.save(&book).unwrap();
        assert_eq!(store.load().unwrap(), book);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&store.path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn connections_saved_before_proxies_existed_still_load() {
        let saved = r#"{"profiles":[{"id":"a","name":"","host":"h","port":22,"user":"u"}]}"#;
        let book: Book = serde_json::from_str(saved).unwrap();
        assert_eq!((&book.profiles[0].proxy, book.profiles[0].note.as_str()), (&None, ""));
    }

    #[test]
    fn a_proxy_is_saved_with_its_connection() {
        let proxy = ProxyServer {
            kind: crate::ssh::proxy::ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: 7890,
            user: Some("me".into()),
        };
        let profile = Profile { proxy: Some(proxy), ..profile("a", "") };
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""kind":"socks5""#), "{text}");
        assert_eq!(serde_json::from_str::<Profile>(&text).unwrap(), profile);
    }

    #[test]
    fn a_note_keeps_its_lines_and_is_left_out_when_empty() {
        let profile = Profile { note: "数据库在 /data\n重启前先通知".into(), ..profile("a", "") };
        let text = serde_json::to_string(&profile).unwrap();
        assert_eq!(serde_json::from_str::<Profile>(&text).unwrap(), profile);
        let plain = serde_json::to_string(&Profile { note: String::new(), ..profile }).unwrap();
        assert!(!plain.contains("note"), "{plain}");
    }

    #[test]
    fn a_damaged_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.json");
        fs::write(&path, "{oops").unwrap();
        assert!(Store::new(path).load().is_err());
    }

    #[test]
    fn editing_replaces_instead_of_adding() {
        let book = Book::default().with_profile(profile("a", "x"));
        let book = book.with_profile(Profile { port: 2222, ..profile("a", "y") });
        assert_eq!(book.profiles.len(), 1);
        assert_eq!(book.profiles[0].port, 2222);
        assert_eq!(book.groups, ["x", "y"]);
    }

    #[test]
    fn removing_a_group_keeps_its_connections() {
        let book = Book::default().with_profile(profile("a", "x")).without_group("x");
        assert!(book.groups.is_empty());
        assert_eq!(book.in_group("").count(), 1);
    }

    #[test]
    fn renaming_onto_an_existing_group_merges() {
        let book = Book::default().with_profile(profile("a", "x")).with_profile(profile("b", "y"));
        let book = book.with_renamed_group("x", "y");
        assert_eq!(book.groups, ["y"]);
        assert_eq!(book.in_group("y").count(), 2);
    }
}
