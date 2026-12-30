use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForSingleObject};

use crate::error::PlatformError;
use crate::handle::OwnedHandle;

/// Manual-reset Win32 event used to request an orderly application shutdown.
///
/// `request` is idempotent and safe to call from any thread. Wrap in `Arc` to
/// share between UI and worker threads. Dropping closes the event handle.
pub struct ShutdownSignal {
    event: OwnedHandle,
}

unsafe impl Send for ShutdownSignal {}
unsafe impl Sync for ShutdownSignal {}

impl ShutdownSignal {
    pub fn new() -> Result<Self, PlatformError> {
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|error| PlatformError::from_windows_error("CreateEventW", error))?;
        Ok(Self {
            event: OwnedHandle::new(event),
        })
    }

    /// Signal shutdown. Repeated calls remain signaled until `reset`.
    pub fn request(&self) -> Result<(), PlatformError> {
        unsafe { SetEvent(self.event.raw()) }
            .map_err(|error| PlatformError::from_windows_error("SetEvent", error))
    }

    /// Reset a previously signaled event, if the hosting loop supports reuse.
    pub fn reset(&self) -> Result<(), PlatformError> {
        unsafe { ResetEvent(self.event.raw()) }
            .map_err(|error| PlatformError::from_windows_error("ResetEvent", error))
    }

    pub fn is_requested(&self) -> bool {
        unsafe { WaitForSingleObject(self.event.raw(), 0) == WAIT_OBJECT_0 }
    }

    /// Wait up to `timeout`; returns `true` if shutdown was requested.
    pub fn wait_timeout(&self, timeout: Duration) -> Result<bool, PlatformError> {
        let milliseconds = timeout.as_millis().min((u32::MAX - 1) as u128) as u32;
        match unsafe { WaitForSingleObject(self.event.raw(), milliseconds) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(PlatformError::last_error("WaitForSingleObject")),
            other => Err(PlatformError::win32("WaitForSingleObject", other.0)),
        }
    }

    /// Block until shutdown is requested.
    pub fn wait(&self) -> Result<(), PlatformError> {
        match unsafe { WaitForSingleObject(self.event.raw(), u32::MAX) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_FAILED => Err(PlatformError::last_error("WaitForSingleObject")),
            other => Err(PlatformError::win32("WaitForSingleObject", other.0)),
        }
    }
}
