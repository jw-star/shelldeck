//! Passwords and passphrases, kept only in the system keychain. On Linux that
//! is the Secret Service: GNOME Keyring, KWallet or KeePassXC.

use keyring::{Entry, Error};

use crate::ssh::client::Secret;

const SERVICE: &str = "ShellDeck";
/// Keeps test runs away from real entries.
const SERVICE_VARIABLE: &str = "SHELLDECK_KEYCHAIN_SERVICE";

/// Entry for the password of a connection's proxy.
pub fn proxy_id(profile_id: &str) -> String {
    format!("{profile_id}/proxy")
}

fn entry(profile_id: &str) -> keyring::Result<Entry> {
    let service = std::env::var(SERVICE_VARIABLE).unwrap_or_else(|_| SERVICE.to_owned());
    Entry::new(&service, profile_id)
}

/// For the user. Not every Linux desktop has a keychain.
pub fn reason(error: &Error) -> String {
    let is_missing = matches!(error, Error::PlatformFailure(_) | Error::NoStorageAccess(_));
    if cfg!(target_os = "linux") && is_missing {
        format!("请安装并解锁 GNOME Keyring 或 KWallet，否则每次连接都要输入密码（{error}）")
    } else {
        error.to_string()
    }
}

pub fn load(profile_id: &str) -> keyring::Result<Option<Secret>> {
    match entry(profile_id)?.get_password() {
        Ok(password) => Ok(Some(Secret::new(password))),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn save(profile_id: &str, secret: &Secret) -> keyring::Result<()> {
    entry(profile_id)?.set_password(secret.expose())
}

pub fn delete(profile_id: &str) -> keyring::Result<()> {
    match entry(profile_id)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(error),
    }
}
