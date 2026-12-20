//! The writer's error type.

/// What the message of every error made from an `io::Error` starts with.
const IO_PREFIX: &str = "io: ";

/// Writer error.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl Error {
    /// Whether writing failed (as against a request that was refused).
    pub fn is_io(&self) -> bool {
        self.0.starts_with(IO_PREFIX)
    }

    /// This error of operation `op`, number `index` of a list, still telling
    /// whether writing failed.
    #[cfg(feature = "json")]
    pub(crate) fn in_op(self, index: usize, op: &str) -> Error {
        match self.0.strip_prefix(IO_PREFIX) {
            Some(message) => Error(format!("{IO_PREFIX}ops[{index}] ({op}): {message}")),
            None => Error(format!("ops[{index}] ({op}): {}", self.0)),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("{IO_PREFIX}{e}"))
    }
}

/// Result with the writer's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
