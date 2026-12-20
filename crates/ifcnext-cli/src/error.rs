//! Command failures: a stable code, an exit code and a message. In machine
//! formats they are printed to stderr as `{"error":{"code","message"}}`.

use ifcnext_ops::{ErrorCode, OpError};
use std::process::ExitCode;

/// The error codes of the command line (`describe` lists them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailCode {
    BadInput,
    Io,
    Ifc,
    Internal,
}

impl FailCode {
    pub fn as_str(self) -> &'static str {
        match self {
            FailCode::BadInput => "bad_input",
            FailCode::Io => "io",
            FailCode::Ifc => "ifc",
            FailCode::Internal => "internal",
        }
    }
}

pub struct Fail {
    pub code: FailCode,
    pub exit: u8,
    pub message: String,
    /// The kind of the `io::Error` this failure came from, if any.
    io_kind: Option<std::io::ErrorKind>,
}

impl Fail {
    pub fn new(code: FailCode, exit: u8, message: impl Into<String>) -> Fail {
        Fail { code, exit, message: message.into(), io_kind: None }
    }
    pub fn input(m: impl Into<String>) -> Fail {
        Fail::new(FailCode::BadInput, 2, m)
    }
    pub fn internal(m: impl Into<String>) -> Fail {
        Fail::new(FailCode::Internal, 3, m)
    }
    /// An `io` failure from `e` (`message` usually ends with `e`).
    pub fn io(message: impl Into<String>, e: &std::io::Error) -> Fail {
        Fail { io_kind: Some(e.kind()), ..Fail::new(FailCode::Io, 2, message) }
    }
    /// The output was closed (e.g. `| head`): not an error. Output is
    /// written through `io::Error`s, so the kind tells; an error that came as
    /// text (`ifcnext::Error`, from reading the input) is never a closed output.
    pub fn is_broken_pipe(&self) -> bool {
        self.io_kind == Some(std::io::ErrorKind::BrokenPipe)
    }
}

impl From<ifcnext::Error> for Fail {
    /// `ifcnext::Error` is text only: an OS error in it means a file problem.
    fn from(e: ifcnext::Error) -> Self {
        let code = if e.0.contains("os error") || e.0.contains("cannot find") { FailCode::Io } else { FailCode::Ifc };
        Fail::new(code, 2, e.0)
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::io(e.to_string(), &e)
    }
}

/// The result of a command.
pub type CommandResult = Result<ExitCode, Fail>;

/// A shared operation's error as a CLI failure (bad requests are bad input).
pub fn op_fail(e: OpError) -> Fail {
    let code = match e.code {
        ErrorCode::Io => FailCode::Io,
        ErrorCode::Ifc => FailCode::Ifc,
        _ => FailCode::BadInput,
    };
    Fail::new(code, 2, e.message)
}
