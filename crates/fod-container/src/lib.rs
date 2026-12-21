//! Readers for the files a PS3 game comes in. Everything here takes untrusted input: every offset is checked, and a
//! damaged file gives an [`Error`], never a panic.
//!
//! No console key is in this crate. The ones needed come from the player's key file ([`keys::KeySet`]).

pub mod be;
pub mod edat;
pub mod image;
pub mod keys;
pub mod pkg;
pub mod rap;
pub mod self_file;
pub mod sfo;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file ends before what it promises.
    #[error("the file is cut short or damaged ({0})")]
    Truncated(&'static str),
    /// The file is not what it should be.
    #[error("{0}")]
    Format(String),
    /// The key file has no such key.
    #[error("the key file has no {0}")]
    MissingKey(String),
    /// No licence given opens this content.
    #[error("no licence file given opens {0}")]
    Licence(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn bad<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::Format(text.into()))
}
