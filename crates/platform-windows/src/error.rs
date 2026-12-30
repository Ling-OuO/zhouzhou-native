use std::fmt;

use windows::Win32::Foundation::GetLastError;

/// Error returned by platform operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// A Win32/Windows API call failed.
    Windows {
        operation: &'static str,
        code: u32,
        message: String,
    },
    /// Caller supplied invalid input.
    InvalidInput(String),
    /// A thread-affine resource was used from the wrong thread.
    ThreadAffinity(&'static str),
}

impl PlatformError {
    pub(crate) fn from_windows_error(operation: &'static str, error: windows::core::Error) -> Self {
        let raw = error.code().0 as u32;
        let code = if raw & 0xFFFF_0000 == 0x8007_0000 {
            raw & 0xFFFF
        } else {
            raw
        };
        Self::Windows {
            operation,
            code,
            message: error.message().to_owned(),
        }
    }

    pub(crate) fn last_error(operation: &'static str) -> Self {
        Self::win32(operation, unsafe { GetLastError().0 })
    }

    pub(crate) fn win32(operation: &'static str, code: u32) -> Self {
        let message = std::io::Error::from_raw_os_error(code as i32).to_string();
        Self::Windows {
            operation,
            code,
            message,
        }
    }

    /// Underlying Win32 error code, when this is a Windows failure.
    pub fn code(&self) -> Option<u32> {
        match self {
            Self::Windows { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// Operation name that produced a Windows failure.
    pub fn operation(&self) -> Option<&'static str> {
        match self {
            Self::Windows { operation, .. } => Some(operation),
            _ => None,
        }
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows {
                operation,
                code,
                message,
            } => write!(
                formatter,
                "{operation} failed (Win32 error {code}): {message}"
            ),
            Self::InvalidInput(message) => write!(formatter, "invalid input: {message}"),
            Self::ThreadAffinity(message) => {
                write!(formatter, "thread affinity violation: {message}")
            }
        }
    }
}

impl std::error::Error for PlatformError {}
