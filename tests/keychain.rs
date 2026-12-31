//! Uses the real login keychain, so it only runs when asked to:
//! `SHELLDECK_KEYCHAIN_SERVICE=ShellDeckTest SHELLDECK_DATA_DIR=$(mktemp -d) cargo test --test keychain -- --ignored`

use shelldeck::{
    secrets::{self, keychain},
    ssh::client::Secret,
};

#[test]
#[ignore = "touches the login keychain"]
fn passwords_of_older_versions_are_moved() {
    for variable in ["SHELLDECK_KEYCHAIN_SERVICE", "SHELLDECK_DATA_DIR"] {
        assert!(std::env::var_os(variable).is_some(), "set {variable} so real entries stay untouched");
    }
    let id = shelldeck::store::new_id();
    let old = keychain::entry(&id).unwrap();
    old.set_password("第一个 密码").unwrap();

    assert_eq!(secrets::load(&id).unwrap(), Some(Secret::new("第一个 密码")));
    assert!(matches!(old.get_password(), Err(keyring::Error::NoEntry)));
    assert_eq!(secrets::load(&id).unwrap(), Some(Secret::new("第一个 密码")));

    old.set_password("again").unwrap();
    secrets::delete(&id).unwrap();
    assert_eq!(secrets::load(&id).unwrap(), None);
}
