//! Where versions up to 0.8.3 kept the passwords. Nothing new goes there.

use keyring::{Entry, Error, Result};

use crate::ssh::client::Secret;

const SERVICE: &str = "ShellDeck";
/// Keeps test runs away from real entries.
const SERVICE_VARIABLE: &str = "SHELLDECK_KEYCHAIN_SERVICE";

pub fn entry(id: &str) -> Result<Entry> {
    let service = std::env::var(SERVICE_VARIABLE).unwrap_or_else(|_| SERVICE.to_owned());
    Entry::new(&service, id)
}

pub(super) fn load(id: &str) -> Result<Option<Secret>> {
    match entry(id).and_then(|entry| entry.get_password()) {
        Ok(password) => Ok(Some(Secret::new(password))),
        Err(error) if is_empty(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn delete(id: &str) -> Result<()> {
    match entry(id).and_then(|entry| entry.delete_credential()) {
        Err(error) if !is_empty(&error) => Err(error),
        _ => Ok(()),
    }
}

/// Many Linux desktops have no keychain at all, and so nothing in it.
fn is_empty(error: &Error) -> bool {
    let is_missing = matches!(error, Error::PlatformFailure(_) | Error::NoStorageAccess(_));
    matches!(error, Error::NoEntry) || (cfg!(target_os = "linux") && is_missing)
}
