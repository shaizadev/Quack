//! The API key lives in the operating system's keychain (macOS Keychain,
//! Windows Credential Manager, Secret Service on Linux), never in
//! `project.toml`: service `quack`, account `openproject:<host>`. One key per
//! OpenProject server, shared by every project that points at it.
//!
//! Nothing here logs or returns the key except [`get_api_key`], which hands
//! it to the caller that needs to send it.

use crate::config::host_of;
use crate::error::{Error, Result};

pub const KEYCHAIN_SERVICE: &str = "quack";

/// The keychain account for a server: `openproject:<host[:port]>`.
pub fn keychain_account(base_url: &str) -> Result<String> {
    Ok(format!("openproject:{}", host_of(base_url)?))
}

fn entry(base_url: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, &keychain_account(base_url)?).map_err(keychain_error)
}

fn keychain_error(e: keyring::Error) -> Error {
    // keyring's messages describe the failure, never the secret.
    Error::Keychain(format!(
        "Quack could not use the system keychain ({e}). On Linux this needs a running Secret Service (GNOME Keyring or KWallet)."
    ))
}

/// Save (or replace) the key for this server. Surrounding whitespace is dropped.
pub fn store_api_key(base_url: &str, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::Config("The API key is empty.".into()));
    }
    if key.chars().any(|c| c.is_control()) {
        return Err(Error::Config("The API key has line breaks or control characters in it. Paste just the key.".into()));
    }
    entry(base_url)?.set_password(key).map_err(keychain_error)
}

/// The saved key, or `None` when there is none for this server.
pub fn get_api_key(base_url: &str) -> Result<Option<String>> {
    match entry(base_url)?.get_password() {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(keychain_error(e)),
    }
}

/// Forget the key for this server. Not having one is fine.
pub fn delete_api_key(base_url: &str) -> Result<()> {
    match entry(base_url)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(keychain_error(e)),
    }
}
