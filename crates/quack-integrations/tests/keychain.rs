//! Talks to the real OS keychain, so it only runs when asked:
//! `QUACK_TEST_KEYCHAIN=1 cargo test -p quack-integrations --test keychain`.
//! (CI machines often have no keychain or no Secret Service.)

use quack_integrations::keychain::{delete_api_key, get_api_key, keychain_account, store_api_key};

fn enabled() -> bool {
    let on = std::env::var("QUACK_TEST_KEYCHAIN").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set QUACK_TEST_KEYCHAIN=1 to use the real keychain");
    }
    on
}

#[test]
fn account_is_openproject_and_host() {
    assert_eq!(keychain_account("https://op.example.com/sub").unwrap(), "openproject:op.example.com");
    assert_eq!(keychain_account("http://localhost:8080").unwrap(), "openproject:localhost:8080");
    assert!(keychain_account("http://op.example.com").is_err());
}

#[test]
fn bad_keys_are_refused_before_the_keychain_is_touched() {
    assert!(store_api_key("https://op.example.com", "   ").is_err());
    assert!(store_api_key("https://op.example.com", "abc\ndef").is_err());
}

#[test]
fn store_get_replace_delete_round_trip() {
    if !enabled() {
        return;
    }
    let base = format!("https://quack-test-{}.invalid", std::process::id());
    assert_eq!(get_api_key(&base).unwrap(), None);
    store_api_key(&base, "  first-key \n").unwrap();
    assert_eq!(get_api_key(&base).unwrap().as_deref(), Some("first-key"));
    store_api_key(&base, "second-key").unwrap();
    assert_eq!(get_api_key(&base).unwrap().as_deref(), Some("second-key"));
    delete_api_key(&base).unwrap();
    assert_eq!(get_api_key(&base).unwrap(), None);
    delete_api_key(&base).unwrap(); // deleting nothing is fine
}
