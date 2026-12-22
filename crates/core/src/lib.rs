//! Rustyard core: registry, search, release-asset resolution and the
//! installation engine. The GUI and CLI are thin layers over this crate.

pub mod api;
pub mod archive;
pub mod assets;
pub mod compat;
pub mod config;
pub mod console;
pub mod credits;
pub mod features;
pub mod funding;
pub mod github;
pub mod install;
pub mod manifest;
pub mod net;
pub mod oxidize;
pub mod parallel;
pub mod pathenv;
pub mod paths;
pub mod pkgmgr;
pub mod platform;
pub mod policy;
pub mod receipts;
pub mod registry;
pub mod replace;
pub mod search;
pub mod self_install;
pub mod self_update;
pub mod start_menu;
pub mod suggest;
pub mod version;
pub mod virustotal;
pub mod wildcard;
pub mod wording;

use std::fmt;
use std::path::Path;

/// Rustyard reports errors to people, not to other programs, so a message is
/// nearly all callers need. The kind is for those that try again later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String, ErrorKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorKind {
    Network,
    Other,
}

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        Error(msg.into(), ErrorKind::Other)
    }

    pub fn network(msg: impl Into<String>) -> Self {
        Error(msg.into(), ErrorKind::Network)
    }

    /// Whether there was no complete answer: no secure connection, a timeout, or a
    /// connection lost halfway. An HTTP error status is an answer.
    pub fn is_network(&self) -> bool {
        self.1 == ErrorKind::Network
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::new(e.to_string())
    }
}

/// Maps an I/O error to "could not {action} {path}: {e}", for `.map_err`.
pub(crate) fn io_at<'a>(action: &'a str, path: &'a Path) -> impl FnOnce(std::io::Error) -> Error + 'a {
    move |e| Error::new(format!("could not {action} {}: {e}", path.display()))
}

#[cfg(feature = "net")]
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::network(format!("network error: {e}"))
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::new(format!("invalid JSON: {e}"))
    }
}

impl From<toml::de::Error> for Error {
    fn from(e: toml::de::Error) -> Self {
        Error::new(format!("invalid TOML: {e}"))
    }
}

impl From<toml::ser::Error> for Error {
    fn from(e: toml::ser::Error) -> Self {
        Error::new(format!("could not write TOML: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::Error::new(format!($($arg)*))) };
}
