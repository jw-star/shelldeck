//! Passwords and passphrases, in a file of their own.
//!
//! They are encrypted with a key that is part of the program, so the folder
//! works on another computer as it is. See `seal` for what that means.
//! Versions up to 0.8.3 kept them in the system's keychain; what is still
//! there is moved here when it is first needed.

pub mod keychain;
mod vault;

use std::{fmt, io};

use crate::{files::data_dir, seal::SealError, ssh::client::Secret};
use vault::Vault;

#[derive(Debug)]
pub enum Error {
    File(io::Error),
    Seal(SealError),
    /// Where an old password may still be.
    Keychain(keyring::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "密码文件：{error}"),
            Self::Seal(error) => write!(f, "密码文件：{error}"),
            Self::Keychain(error) => write!(f, "没能从系统钥匙串读取旧密码：{error}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::File(error)
    }
}

impl From<SealError> for Error {
    fn from(error: SealError) -> Self {
        Self::Seal(error)
    }
}

/// Entry for the password of a connection's proxy.
pub fn proxy_id(profile_id: &str) -> String {
    format!("{profile_id}/proxy")
}

fn vault() -> Vault {
    Vault::new(data_dir().join("passwords.json"))
}

/// The keychain may ask the user first, if the password is still there.
pub fn load(id: &str) -> Result<Option<Secret>, Error> {
    load_from(&vault(), id, keychain::load, keychain::delete)
}

pub fn save(id: &str, secret: &Secret) -> Result<(), Error> {
    vault().save(id, secret)?;
    // An older one there is of no use, and does no harm: this one comes first.
    let _ = keychain::delete(id);
    Ok(())
}

pub fn delete(id: &str) -> Result<(), Error> {
    vault().delete(id)?;
    // Otherwise it would come back from there.
    keychain::delete(id).map_err(Error::Keychain)
}

fn load_from(
    vault: &Vault,
    id: &str,
    old: impl FnOnce(&str) -> keyring::Result<Option<Secret>>,
    remove_old: impl FnOnce(&str) -> keyring::Result<()>,
) -> Result<Option<Secret>, Error> {
    if let Some(secret) = vault.load(id)? {
        return Ok(Some(secret));
    }
    let Some(secret) = old(id).map_err(Error::Keychain)? else {
        return Ok(None);
    };
    vault.save(id, &secret)?;
    // Left there, it does no harm.
    let _ = remove_old(id);
    Ok(Some(secret))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_password_is_moved_from_the_keychain_once() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::new(folder.path().join("passwords.json"));
        let is_removed = Cell::new(false);
        let remove = |_: &str| {
            is_removed.set(true);
            Ok(())
        };
        let found = load_from(&vault, "a", |_| Ok(Some(Secret::new("pw"))), remove).unwrap();
        assert_eq!(found, Some(Secret::new("pw")));
        assert!(is_removed.get());
        // From now on nobody asks the keychain.
        let found = load_from(&vault, "a", |_| panic!("asked again"), |_| Ok(())).unwrap();
        assert_eq!(found, Some(Secret::new("pw")));
    }

    #[test]
    fn a_password_that_could_not_be_moved_stays_in_the_keychain() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("passwords.json");
        std::fs::write(&path, "{damaged").unwrap();
        let old = |_: &str| -> keyring::Result<Option<Secret>> { Ok(Some(Secret::new("pw"))) };
        assert!(load_from(&Vault::new(path), "a", old, |_| panic!("removed")).is_err());
        let vault = Vault::new(folder.path().join("other.json"));
        let refused = |_: &str| Err(keyring::Error::NoEntry);
        assert!(load_from(&vault, "a", refused, |_| panic!("removed")).is_err());
    }
}
