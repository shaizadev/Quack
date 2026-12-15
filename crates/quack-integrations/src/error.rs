//! Errors, worded for the person at the keyboard. `Display` is safe to show
//! as it is: it never contains the API key.

/// What went wrong, in broad strokes, so a UI can react (for example, ask for
/// a new key on [`ErrorKind::Auth`]) without parsing text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The settings in `project.toml` or the API key are missing or unusable.
    Config,
    /// The system keychain failed.
    Keychain,
    /// OpenProject refused the key (401).
    Auth,
    /// The account is not allowed to do that (403).
    Permission,
    /// The project, type or address was not found.
    NotFound,
    /// OpenProject rejected the content (422).
    Validation,
    /// No answer in time, no network, or a TLS problem.
    Network,
    /// OpenProject answered with something unexpected or an error of its own.
    Server,
    /// A local file (the attachment) could not be used.
    File,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Bad or missing settings.
    #[error("{0}")]
    Config(String),
    /// The OS keychain could not be used.
    #[error("{0}")]
    Keychain(String),
    #[error("Quack has no OpenProject API key for {host} yet. Create one in OpenProject under My account > Access tokens, then save it in Quack.")]
    NoApiKey { host: String },
    #[error("OpenProject at {host} did not accept the API key. It may have been revoked or mistyped. Create a new one under My account > Access tokens and save it in Quack.")]
    Unauthorized { host: String },
    #[error("OpenProject says your account is not allowed to do that{}. Ask a project admin for the right role.", detail(.message))]
    Forbidden { message: String },
    #[error("I could not find the OpenProject project \"{project}\" on {host}. Check the project identifier (the short name in its address), and that your account can see it.")]
    ProjectNotFound { project: String, host: String },
    #[error("The project \"{project}\" has no work package type called \"{type_name}\". It offers: {}.", .available.join(", "))]
    TypeNotFound { type_name: String, project: String, available: Vec<String> },
    #[error("{url} answered, but it does not look like the OpenProject API. Check the address in your project settings.")]
    NotOpenProject { url: String },
    #[error("OpenProject did not accept the bug: {0}")]
    Validation(String),
    #[error("OpenProject at {host} did not answer in time. Check your connection (or VPN) and try again.")]
    Timeout { host: String },
    #[error("I could not reach OpenProject at {host} ({detail}). Check your connection (or VPN) and try again.")]
    Offline { host: String, detail: String },
    #[error("I could not make a secure connection to {host} ({detail}). If your company uses its own certificate, it needs to be trusted by the operating system.")]
    Tls { host: String, detail: String },
    #[error("OpenProject at {host} sent me somewhere else ({location}). Use that address in your project settings instead.")]
    Redirected { host: String, location: String },
    #[error("OpenProject is getting too many requests. Wait a moment and try again.")]
    RateLimited,
    #[error("OpenProject had a problem (HTTP {status}){}. Try again in a bit.", detail(.message))]
    Server { status: u16, message: String },
    #[error("OpenProject answered with an unexpected HTTP {status}{}.", detail(.message))]
    Unexpected { status: u16, message: String },
    /// The screenshot or other attachment could not be read or is too big.
    #[error("{0}")]
    Attachment(String),
}

fn detail(message: &str) -> String {
    if message.is_empty() { String::new() } else { format!(": {message}") }
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::Config(_) | Error::NoApiKey { .. } => ErrorKind::Config,
            Error::Keychain(_) => ErrorKind::Keychain,
            Error::Unauthorized { .. } => ErrorKind::Auth,
            Error::Forbidden { .. } => ErrorKind::Permission,
            Error::ProjectNotFound { .. } | Error::TypeNotFound { .. } | Error::NotOpenProject { .. } => ErrorKind::NotFound,
            Error::Validation(_) => ErrorKind::Validation,
            Error::Timeout { .. } | Error::Offline { .. } | Error::Tls { .. } | Error::Redirected { .. } => ErrorKind::Network,
            Error::RateLimited | Error::Server { .. } | Error::Unexpected { .. } => ErrorKind::Server,
            Error::Attachment(_) => ErrorKind::File,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
