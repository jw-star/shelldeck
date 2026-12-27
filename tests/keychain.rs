//! Uses the real login keychain, so it only runs when asked to:
//! `SHELLDECK_KEYCHAIN_SERVICE=ShellDeckTest cargo test --test keychain -- --ignored`

use shelldeck::{secrets, ssh::client::Secret};

#[test]
#[ignore = "touches the login keychain"]
fn secrets_are_saved_replaced_and_deleted() {
    assert!(
        std::env::var_os("SHELLDECK_KEYCHAIN_SERVICE").is_some(),
        "set SHELLDECK_KEYCHAIN_SERVICE so real entries stay untouched"
    );
    let id = shelldeck::store::new_id();
    assert_eq!(secrets::load(&id).unwrap(), None);
    secrets::delete(&id).unwrap();

    for text in ["first", "第二个 密码"] {
        secrets::save(&id, &Secret::new(text)).unwrap();
        assert_eq!(secrets::load(&id).unwrap(), Some(Secret::new(text)));
    }

    secrets::delete(&id).unwrap();
    assert_eq!(secrets::load(&id).unwrap(), None);
}
