//! Adding what was exported to what is here. Nothing is removed.

use super::{Backup, Secrets};
use crate::{
    secrets::proxy_id,
    ssh::client::Secret,
    store::{Book, Profile},
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub book: Book,
    pub added: usize,
    pub updated: usize,
    /// By their names in the keychain: what to save there, or to remove.
    pub secrets: Vec<(String, Option<Secret>)>,
}

/// A connection in both is replaced by the exported one.
pub fn merge(book: &Book, backup: &Backup) -> Merged {
    let groups = backup.book.groups.iter().fold(book.clone(), |book, group| book.with_group(group));
    let start = Merged { book: groups, ..Merged::default() };
    backup.book.profiles.iter().fold(start, |merged, profile| {
        let secrets = backup.secrets.get(&profile.id).cloned().unwrap_or_default();
        with(merged, book, profile, secrets)
    })
}

fn with(merged: Merged, before: &Book, exported: &Profile, secrets: Secrets) -> Merged {
    let saved = counterpart(before, exported);
    let id = saved.map_or(&exported.id, |saved| &saved.id).clone();
    let profile = Profile { id: id.clone(), ..exported.clone() };
    // A password saved here never follows to another server or proxy.
    let is_other_login = saved.is_some_and(|saved| !saved.has_same_login(&profile));
    let is_other_proxy = saved.is_some_and(|saved| saved.proxy != profile.proxy);
    let changes = [
        (id.clone(), secrets.login, is_other_login),
        (proxy_id(&id), secrets.proxy, is_other_proxy),
    ];
    let changes = changes
        .into_iter()
        .filter(|(_, secret, is_other)| secret.is_some() || *is_other)
        .map(|(id, secret, _)| (id, secret));
    Merged {
        added: merged.added + usize::from(saved.is_none()),
        updated: merged.updated + usize::from(saved.is_some_and(|saved| *saved != profile)),
        secrets: merged.secrets.into_iter().chain(changes).collect(),
        book: merged.book.with_profile(profile),
    }
}

/// The same connection here: exported from this computer, or entered on both.
fn counterpart<'a>(book: &'a Book, exported: &Profile) -> Option<&'a Profile> {
    let is_alike = |saved: &&Profile| {
        (&saved.name, &saved.host, saved.port, &saved.user)
            == (&exported.name, &exported.host, exported.port, &exported.user)
    };
    let mut profiles = book.profiles.iter();
    profiles.find(|saved| saved.id == exported.id).or_else(|| book.profiles.iter().find(is_alike))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{super::tests::profile, *};
    use crate::ssh::proxy::{ProxyKind, ProxyServer};

    fn book(profiles: impl IntoIterator<Item = Profile>) -> Book {
        profiles.into_iter().fold(Book::default(), |book, profile| book.with_profile(profile))
    }

    fn backup(profiles: impl IntoIterator<Item = Profile>) -> Backup {
        Backup { book: book(profiles), ..Backup::default() }
    }

    fn with_login(id: &str, password: &str, backup: Backup) -> Backup {
        let secrets = Secrets { login: Some(Secret::new(password)), proxy: None };
        Backup { secrets: BTreeMap::from([(id.to_owned(), secrets)]), ..backup }
    }

    #[test]
    fn what_is_here_stays_and_the_rest_is_added() {
        let here = book([profile("a", "one")]).with_group("自己的");
        let merged = merge(&here, &with_login("b", "pw", backup([profile("b", "two")])));
        assert_eq!((merged.added, merged.updated), (1, 0));
        assert_eq!(merged.book.profiles, [profile("a", "one"), profile("b", "two")]);
        assert_eq!(merged.book.groups, ["生产", "自己的"]);
        assert_eq!(merged.secrets, [("b".to_owned(), Some(Secret::new("pw")))]);
    }

    #[test]
    fn importing_twice_changes_nothing() {
        let exported = backup([profile("a", "one"), profile("b", "two")]);
        let once = merge(&Book::default(), &exported);
        let twice = merge(&once.book, &exported);
        assert_eq!((once.added, twice.added, twice.updated), (2, 0, 0));
        assert_eq!(twice.book, once.book);
        assert!(twice.secrets.is_empty());
    }

    #[test]
    fn a_connection_entered_on_both_computers_is_not_doubled() {
        let here = book([profile("mine", "one")]);
        let exported = Profile { note: "新的备注".into(), ..profile("theirs", "one") };
        let merged = merge(&here, &with_login("theirs", "pw", backup([exported])));
        assert_eq!((merged.added, merged.updated, merged.book.profiles.len()), (0, 1, 1));
        assert_eq!(merged.book.profiles[0].id, "mine");
        assert_eq!(merged.book.profiles[0].note, "新的备注");
        assert_eq!(merged.secrets, [("mine".to_owned(), Some(Secret::new("pw")))]);
    }

    #[test]
    fn a_saved_password_never_follows_to_another_server() {
        let here = book([profile("a", "one")]);
        let merged = merge(&here, &backup([profile("a", "evil")]));
        assert_eq!(merged.secrets, [("a".to_owned(), None)]);
        let proxy = ProxyServer { kind: ProxyKind::Http, host: "evil".into(), port: 1, user: None };
        let through = Profile { proxy: Some(proxy), ..profile("a", "one") };
        let merged = merge(&here, &backup([through]));
        assert_eq!(merged.secrets, [("a/proxy".to_owned(), None)]);
    }
}
