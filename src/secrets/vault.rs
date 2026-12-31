//! The file with the passwords, each encrypted by itself.

use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};

use super::Error;
use crate::{files, seal::{SealError, Sealed}, ssh::client::Secret};

/// Changes read the file and write it again, and must not overlap.
static CHANGING: Mutex<()> = Mutex::new(());

#[derive(Default, Serialize, Deserialize)]
struct Passwords {
    #[serde(default)]
    passwords: BTreeMap<String, Sealed>,
}

pub(super) struct Vault {
    path: PathBuf,
}

impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self, id: &str) -> Result<Option<Secret>, Error> {
        let file = self.read()?;
        let Some(sealed) = file.passwords.get(id) else {
            return Ok(None);
        };
        let text = String::from_utf8(sealed.open_built_in(id)?).map_err(|_| SealError::Malformed)?;
        Ok(Some(Secret::new(text)))
    }

    pub fn save(&self, id: &str, secret: &Secret) -> Result<(), Error> {
        let sealed = Sealed::built_in(secret.expose().as_bytes(), id)?;
        self.change(|mut passwords| {
            passwords.insert(id.to_owned(), sealed);
            passwords
        })
    }

    pub fn delete(&self, id: &str) -> Result<(), Error> {
        if !self.read()?.passwords.contains_key(id) {
            return Ok(());
        }
        self.change(|mut passwords| {
            passwords.remove(id);
            passwords
        })
    }

    fn change(
        &self,
        change: impl FnOnce(BTreeMap<String, Sealed>) -> BTreeMap<String, Sealed>,
    ) -> Result<(), Error> {
        // It guards no data that could be left half changed.
        let _changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        let file = Passwords { passwords: change(self.read()?.passwords) };
        let bytes = serde_json::to_vec_pretty(&file).map_err(io::Error::from)?;
        Ok(files::write_private(&self.path, &bytes)?)
    }

    /// A damaged file is an error, so that saving cannot wipe it.
    fn read(&self) -> io::Result<Passwords> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Passwords::default()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(folder: &tempfile::TempDir) -> Vault {
        Vault::new(folder.path().join("sub/passwords.json"))
    }

    #[test]
    fn passwords_are_saved_replaced_and_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let vault = vault(&folder);
        assert_eq!(vault.load("a").unwrap(), None);
        vault.delete("a").unwrap();
        assert!(!vault.path.exists());
        vault.save("b", &Secret::new("other")).unwrap();
        for text in ["first", "第二个 密码"] {
            vault.save("a", &Secret::new(text)).unwrap();
            assert_eq!(vault.load("a").unwrap(), Some(Secret::new(text)));
        }
        vault.delete("a").unwrap();
        assert_eq!(vault.load("a").unwrap(), None);
        assert_eq!(vault.load("b").unwrap(), Some(Secret::new("other")));
    }

    #[test]
    fn the_file_is_private_and_shows_no_password() {
        let folder = tempfile::tempdir().unwrap();
        let vault = vault(&folder);
        vault.save("a", &Secret::new("hunter2")).unwrap();
        assert!(!fs::read_to_string(&vault.path).unwrap().contains("hunter2"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&vault.path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_damaged_file_is_reported_and_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::new(folder.path().join("passwords.json"));
        fs::write(&vault.path, "{").unwrap();
        assert!(vault.load("a").is_err() && vault.save("a", &Secret::new("x")).is_err());
        assert_eq!(fs::read_to_string(&vault.path).unwrap(), "{");
    }

    #[test]
    fn changes_at_the_same_time_are_all_kept() {
        let folder = tempfile::tempdir().unwrap();
        let vault = vault(&folder);
        let ids: Vec<String> = (0..16).map(|number| number.to_string()).collect();
        std::thread::scope(|scope| {
            for id in &ids {
                scope.spawn(|| vault.save(id, &Secret::new(id.as_str())).unwrap());
            }
        });
        assert!(ids.iter().all(|id| vault.load(id).unwrap() == Some(Secret::new(id.as_str()))));
    }
}
