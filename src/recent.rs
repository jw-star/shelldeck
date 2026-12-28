//! Which saved connections were used last, newest first.

use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::files;

/// More than are shown: some may belong to connections deleted since.
const MAX_VISITS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    /// The id of the saved connection.
    pub id: String,
    /// In Unix seconds.
    pub at: u64,
}

#[derive(Clone, Debug)]
pub struct RecentStore {
    path: PathBuf,
}

impl RecentStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> io::Result<Vec<Visit>> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Puts the connection on top and returns the new list.
    pub fn visit(&self, id: &str, at: u64) -> io::Result<Vec<Visit>> {
        let visits: Vec<Visit> = std::iter::once(Visit { id: id.to_owned(), at })
            .chain(self.load()?.into_iter().filter(|visit| visit.id != id))
            .take(MAX_VISITS)
            .collect();
        self.write(&visits)?;
        Ok(visits)
    }

    /// Also puts a damaged file right.
    pub fn clear(&self) -> io::Result<()> {
        self.write(&[])
    }

    fn write(&self, visits: &[Visit]) -> io::Result<()> {
        files::write_private(&self.path, &serde_json::to_vec_pretty(visits)?)
    }
}

/// Unix seconds.
pub fn now() -> u64 {
    // A clock before 1970 is no reason to fail.
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(visits: &[Visit]) -> Vec<&str> {
        visits.iter().map(|visit| visit.id.as_str()).collect()
    }

    #[test]
    fn a_connection_is_listed_once_with_the_newest_on_top() {
        let dir = tempfile::tempdir().unwrap();
        let store = RecentStore::new(dir.path().join("recent.json"));
        assert!(store.load().unwrap().is_empty());
        for (id, at) in [("a", 1), ("b", 2), ("a", 3)] {
            store.visit(id, at).unwrap();
        }
        let visits = store.load().unwrap();
        assert_eq!((ids(&visits), visits[0].at), (vec!["a", "b"], 3));
        for number in 0..30 {
            store.visit(&number.to_string(), 4).unwrap();
        }
        let visits = store.load().unwrap();
        assert_eq!((visits.len(), visits[0].id.as_str()), (MAX_VISITS, "29"));
        store.clear().unwrap();
        assert!(store.load().unwrap().is_empty());
    }

    #[test]
    fn a_damaged_file_is_only_replaced_by_clearing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recent.json");
        fs::write(&path, "[{").unwrap();
        let store = RecentStore::new(path.clone());
        assert!(store.visit("a", 1).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "[{");
        store.clear().unwrap();
        assert!(store.load().unwrap().is_empty());
    }
}
