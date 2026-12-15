//! Quack's integrations with the trackers teams already use. First one:
//! filing a Bug in OpenProject from a failed row.
//!
//! The API is blocking and made of plain structs with owned `String`s, so
//! both the Rust overlay and Swift (through UniFFI) can call it from a
//! background thread:
//!
//! ```no_run
//! use quack_integrations::{openproject, BugDraft, Client, OpenProjectConfig};
//! # fn run(project: &quack_core::Project) -> quack_integrations::Result<()> {
//! let config = OpenProjectConfig::from_project(project)?.expect("OpenProject is not set up");
//! let client = Client::from_keychain(config)?; // the key lives in the OS keychain
//! let draft = BugDraft { row_id: "TC-12".into(), scenario: "Pay with an expired card".into(), ..Default::default() };
//! if let Some(found) = client.find_open_duplicates(&draft.row_id)?.first() {
//!     println!("already filed as #{} ({})", found.display_id, found.url);
//! } else {
//!     let bug = client.create_bug(&draft)?;
//!     println!("filed {}", bug.url);
//! }
//! # Ok(()) }
//! ```

pub mod client;
pub mod config;
pub mod draft;
pub mod error;
pub mod keychain;

pub use client::{Client, CreatedBug, CurrentUser, ExistingBug, ProjectInfo, WorkType};
pub use config::OpenProjectConfig;
pub use draft::{BugDraft, SUBJECT_MAX, subject_prefix};
pub use error::{Error, ErrorKind, Result};
pub use keychain::{delete_api_key, get_api_key, store_api_key};

/// One-call helpers for a UI: load the key from the keychain and go.
pub mod openproject {
    use super::*;

    /// Check the saved key and the project and type, ending with who the key belongs to.
    pub fn test_setup(config: &OpenProjectConfig) -> Result<CurrentUser> {
        let client = Client::from_keychain(config.clone())?;
        let user = client.test_connection()?;
        let project = client.find_project()?;
        client.find_type(&project)?;
        Ok(user)
    }

    /// Open duplicates of a row (see [`Client::find_open_duplicates`]).
    pub fn find_duplicates(config: &OpenProjectConfig, row_id: &str) -> Result<Vec<ExistingBug>> {
        Client::from_keychain(config.clone())?.find_open_duplicates(row_id)
    }

    /// File a bug (see [`Client::create_bug`]).
    pub fn file_bug(config: &OpenProjectConfig, draft: &BugDraft) -> Result<CreatedBug> {
        Client::from_keychain(config.clone())?.create_bug(draft)
    }
}
