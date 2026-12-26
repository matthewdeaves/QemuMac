//! The one error type: a message for the user and the exit status.

use std::fmt;

#[derive(Debug)]
pub struct Fail {
    pub message: String,
    pub code: i32,
}

pub type Result<T> = std::result::Result<T, Fail>;

impl Fail {
    pub fn new(message: impl Into<String>) -> Self {
        Fail {
            message: message.into(),
            code: 1,
        }
    }

    /// Leave with this status and print nothing more.
    pub fn quiet(code: i32) -> Self {
        Fail {
            message: String::new(),
            code,
        }
    }
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// `fail!("...{x}")` returns early with a message.
#[macro_export]
macro_rules! fail {
    ($($arg:tt)*) => {
        return Err($crate::fail::Fail::new(format!($($arg)*)))
    };
}

/// Attach what was being done, and what to do, to a system error.
pub trait Context<T> {
    fn context(self, what: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E: fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, what: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|e| Fail::new(format!("{}: {e}", what())))
    }
}
