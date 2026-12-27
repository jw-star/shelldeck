//! The remote folders that were opened, for each server, newest first.

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use crate::files;

const MAX_FOLDERS: usize = 50;

type Servers = BTreeMap<String, Vec<String>>;

#[derive(Clone, Debug)]
pub struct FolderStore {
    path: PathBuf,
    /// `user@host:port`
    server: String,
}

impl FolderStore {
    pub fn new(path: PathBuf, server: String) -> Self {
        Self { path, server }
    }

    /// Always from the file: other tabs may show the same server.
    fn read(&self) -> io::Result<Servers> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Servers::new()),
            Err(error) => Err(error),
        }
    }

    pub fn load(&self) -> io::Result<Vec<String>> {
        Ok(self.read()?.remove(&self.server).unwrap_or_default())
    }

    /// Puts the folder on top and returns the new list.
    pub fn visit(&self, folder: &str) -> io::Result<Vec<String>> {
        let mut servers = self.read()?;
        let known = servers.remove(&self.server).unwrap_or_default();
        if known.first().is_some_and(|first| first == folder) {
            return Ok(known);
        }
        let folders: Vec<String> = std::iter::once(folder.to_owned())
            .chain(known.into_iter().filter(|other| other != folder))
            .take(MAX_FOLDERS)
            .collect();
        servers.insert(self.server.clone(), folders.clone());
        self.write(&servers)?;
        Ok(folders)
    }

    /// Forgets the folders of this server only.
    pub fn clear(&self) -> io::Result<()> {
        let mut servers = self.read()?;
        servers.remove(&self.server);
        self.write(&servers)
    }

    fn write(&self, servers: &Servers) -> io::Result<()> {
        files::write_private(&self.path, &serde_json::to_vec_pretty(servers)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_listed_once_with_the_newest_on_top() {
        let dir = tempfile::tempdir().unwrap();
        let store = FolderStore::new(dir.path().join("folders.json"), "a@h:22".into());
        for folder in ["/", "/etc", "/etc", "/"] {
            store.visit(folder).unwrap();
        }
        assert_eq!(store.load().unwrap(), ["/", "/etc"]);
        for number in 0..60 {
            store.visit(&format!("/{number}")).unwrap();
        }
        let folders = store.load().unwrap();
        assert_eq!((folders.len(), folders[0].as_str()), (MAX_FOLDERS, "/59"));
    }

    #[test]
    fn servers_are_kept_and_cleared_apart() {
        let dir = tempfile::tempdir().unwrap();
        let store = |server: &str| FolderStore::new(dir.path().join("folders.json"), server.into());
        store("a@h:22").visit("/a").unwrap();
        store("a@h:2222").visit("/b").unwrap();
        store("a@h:22").clear().unwrap();
        assert!(store("a@h:22").load().unwrap().is_empty());
        assert_eq!(store("a@h:2222").load().unwrap(), ["/b"]);
    }

    #[test]
    fn a_damaged_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.json");
        fs::write(&path, "{").unwrap();
        let store = FolderStore::new(path.clone(), "a@h:22".into());
        assert!(store.visit("/a").is_err() && store.clear().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{");
    }
}
