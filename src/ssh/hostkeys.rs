//! Host key verification against ShellDeck's own known_hosts file.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use russh::keys::{
    HashAlg, PublicKey,
    known_hosts::{known_host_keys_path, learn_known_hosts_path},
};

#[derive(Clone, Debug)]
pub struct HostKeyStore {
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Trusted,
    Unknown,
    /// Keys are on record for this host and none of them match.
    Changed { known: Vec<String> },
}

impl HostKeyStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn known_keys(&self, host: &str, port: u16) -> io::Result<Vec<PublicKey>> {
        Ok(self.records(host, port)?.into_iter().map(|(_, key)| key).collect())
    }

    /// Any key other than a recorded one counts as changed, including one of
    /// another algorithm: otherwise an impostor could offer a key type we have
    /// not seen and be treated as a first contact.
    pub fn check(&self, host: &str, port: u16, key: &PublicKey) -> io::Result<Verdict> {
        let known = self.known_keys(host, port)?;
        if known.is_empty() {
            return Ok(Verdict::Unknown);
        }
        if known.iter().any(|recorded| recorded.key_data() == key.key_data()) {
            return Ok(Verdict::Trusted);
        }
        Ok(Verdict::Changed {
            known: known.iter().map(fingerprint).collect(),
        })
    }

    pub fn trust(&self, host: &str, port: u16, key: &PublicKey) -> io::Result<()> {
        learn_known_hosts_path(host, port, key, &self.path).map_err(io::Error::other)
    }

    /// Drops every record of the host, so the next connection asks again.
    pub fn forget(&self, host: &str, port: u16) -> io::Result<()> {
        let lines: Vec<usize> = self.records(host, port)?.into_iter().map(|(line, _)| line).collect();
        if lines.is_empty() {
            return Ok(());
        }
        let kept: String = fs::read_to_string(&self.path)?
            .lines()
            .enumerate()
            .filter(|(index, _)| !lines.contains(&(index + 1)))
            .flat_map(|(_, line)| [line, "\n"])
            .collect();
        crate::files::write_private(&self.path, kept.as_bytes())
    }

    fn records(&self, host: &str, port: u16) -> io::Result<Vec<(usize, PublicKey)>> {
        // russh reports an unreadable file as "no keys", which would turn a
        // permission problem into a first-contact prompt.
        match fs::File::open(&self.path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        }
        known_host_keys_path(host, port, &self.path).map_err(io::Error::other)
    }
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::parse_public_key_base64;

    const KEY_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const KEY_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X";

    fn key(base64: &str) -> PublicKey {
        parse_public_key_base64(base64).unwrap()
    }

    fn store() -> (tempfile::TempDir, HostKeyStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = HostKeyStore::new(dir.path().join("known_hosts"));
        (dir, store)
    }

    #[test]
    fn first_contact_is_unknown_and_trusting_it_sticks() {
        let (_dir, store) = store();
        assert_eq!(store.check("a.example", 22, &key(KEY_A)).unwrap(), Verdict::Unknown);
        store.trust("a.example", 22, &key(KEY_A)).unwrap();
        assert_eq!(store.check("a.example", 22, &key(KEY_A)).unwrap(), Verdict::Trusted);
    }

    #[test]
    fn a_different_key_is_reported_as_changed() {
        let (_dir, store) = store();
        store.trust("a.example", 22, &key(KEY_A)).unwrap();
        let verdict = store.check("a.example", 22, &key(KEY_B)).unwrap();
        assert_eq!(verdict, Verdict::Changed { known: vec![fingerprint(&key(KEY_A))] });
    }

    #[test]
    fn ports_are_separate_hosts() {
        let (_dir, store) = store();
        store.trust("a.example", 22, &key(KEY_A)).unwrap();
        assert_eq!(store.check("a.example", 2222, &key(KEY_B)).unwrap(), Verdict::Unknown);
    }

    #[test]
    fn forgetting_one_host_keeps_the_others() {
        let (_dir, store) = store();
        store.trust("a.example", 2222, &key(KEY_A)).unwrap();
        store.trust("b.example", 22, &key(KEY_B)).unwrap();
        store.forget("a.example", 2222).unwrap();
        assert_eq!(store.check("a.example", 2222, &key(KEY_A)).unwrap(), Verdict::Unknown);
        assert_eq!(store.check("b.example", 22, &key(KEY_B)).unwrap(), Verdict::Trusted);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_store_is_an_error_not_a_first_contact() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, store) = store();
        store.trust("a.example", 22, &key(KEY_A)).unwrap();
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o000)).unwrap();
        assert!(store.check("a.example", 22, &key(KEY_A)).is_err());
    }
}
