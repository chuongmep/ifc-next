//! The error of a conversion: a kind a front end can map to its own codes,
//! and a message for people.

use std::fmt;

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// A bad option, or an option this format cannot honour.
    Option,
    /// The output exists and [`crate::Options::overwrite`] is off.
    Exists,
    /// Reading the model or writing the output failed.
    Io,
    /// The model lacks what the format needs (XER without tasks, ...).
    Model,
    /// A program the format needs is missing or failed (DuckDB).
    Tool,
    /// The output would pass a limit of the format (4 GiB GLB, ...).
    Limit,
}

/// A conversion error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// What went wrong.
    pub kind: ErrorKind,
    /// For people.
    pub message: String,
}

/// Result with the crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error { kind, message: message.into() }
    }
    pub(crate) fn option(message: impl Into<String>) -> Error {
        Error::new(ErrorKind::Option, message)
    }
    pub(crate) fn model(message: impl Into<String>) -> Error {
        Error::new(ErrorKind::Model, message)
    }
    pub(crate) fn limit(message: impl Into<String>) -> Error {
        Error::new(ErrorKind::Limit, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        let kind = match e.kind() {
            std::io::ErrorKind::AlreadyExists => ErrorKind::Exists,
            // a memory output over its limit
            std::io::ErrorKind::FileTooLarge => ErrorKind::Limit,
            _ => ErrorKind::Io,
        };
        Error::new(kind, e.to_string())
    }
}

impl From<ifcnext::Error> for Error {
    fn from(e: ifcnext::Error) -> Error {
        Error::new(ErrorKind::Io, e.0)
    }
}
