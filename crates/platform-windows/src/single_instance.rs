use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_ALREADY_EXISTS, NO_ERROR};
use windows::Win32::System::Threading::CreateMutexW;

use crate::error::PlatformError;
use crate::handle::OwnedHandle;
use crate::wide::to_wide_null;
use crate::window::{activate_existing_window, ActivationOutcome, WindowTarget};

/// Result of acquiring a single-instance mutex.
#[derive(Debug)]
pub enum AcquireOutcome {
    /// This process now owns the instance guard.
    Acquired(SingleInstance),
    /// Another instance already owns the mutex; activation is best-effort.
    AlreadyRunning {
        activation: Result<Option<ActivationOutcome>, PlatformError>,
    },
}

/// Named-mutex guard for a per-session single-instance application.
///
/// The guard does not take mutex ownership; existence of the named object is
/// the exclusivity signal. Dropping the guard closes the last handle and lets a
/// later process acquire the instance.
#[derive(Debug)]
pub struct SingleInstance {
    _handle: OwnedHandle,
    object_name: String,
}

// A kernel mutex handle may be closed from any thread.
unsafe impl Send for SingleInstance {}
unsafe impl Sync for SingleInstance {}

impl SingleInstance {
    /// Build a stable per-session object name from an application identifier.
    pub fn object_name(app_id: &str) -> Result<String, PlatformError> {
        let trimmed = app_id.trim();
        if trimmed.is_empty() {
            return Err(PlatformError::InvalidInput(
                "app_id must not be empty".into(),
            ));
        }
        if trimmed.chars().any(|character| character == '\0') {
            return Err(PlatformError::InvalidInput(
                "app_id must not contain NUL".into(),
            ));
        }

        let mut sanitized = String::with_capacity(trimmed.len());
        for character in trimmed.chars() {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                sanitized.push(character);
            } else {
                sanitized.push('_');
            }
        }
        if sanitized.len() > 160 {
            return Err(PlatformError::InvalidInput(
                "app_id is too long (max 160 ASCII characters)".into(),
            ));
        }
        Ok(format!("Local\\ZhouzhouRadio.{sanitized}"))
    }

    /// Try to acquire the single-instance guard.
    ///
    /// `Ok(None)` means another instance already owns the mutex.
    pub fn try_acquire(app_id: &str) -> Result<Option<Self>, PlatformError> {
        let object_name = Self::object_name(app_id)?;
        let wide_name = to_wide_null(&object_name);

        unsafe {
            SetLastError(NO_ERROR);
            let handle = CreateMutexW(None, false, PCWSTR(wide_name.as_ptr()))
                .map_err(|error| PlatformError::from_windows_error("CreateMutexW", error))?;
            let owned = OwnedHandle::new(handle);
            let last_error = GetLastError();
            if last_error == ERROR_ALREADY_EXISTS {
                drop(owned);
                Ok(None)
            } else if last_error != NO_ERROR {
                Err(PlatformError::win32("CreateMutexW", last_error.0))
            } else {
                Ok(Some(Self {
                    _handle: owned,
                    object_name,
                }))
            }
        }
    }

    /// Acquire the mutex or activate the window of an already-running instance.
    pub fn acquire_or_activate(
        app_id: &str,
        target: &WindowTarget,
    ) -> Result<AcquireOutcome, PlatformError> {
        match Self::try_acquire(app_id)? {
            Some(instance) => Ok(AcquireOutcome::Acquired(instance)),
            None => Ok(AcquireOutcome::AlreadyRunning {
                activation: activate_existing_window(target),
            }),
        }
    }

    /// Full kernel object name, e.g. `Local\ZhouzhouRadio.zhouzhou-radio`.
    pub fn name(&self) -> &str {
        &self.object_name
    }
}

#[cfg(test)]
mod tests {
    use super::SingleInstance;
    use crate::PlatformError;

    #[test]
    fn object_name_is_sanitized_and_session_local() {
        assert_eq!(
            SingleInstance::object_name(" zhouzhou-radio ").unwrap(),
            "Local\\ZhouzhouRadio.zhouzhou-radio"
        );
        assert_eq!(
            SingleInstance::object_name("my app/测试").unwrap(),
            "Local\\ZhouzhouRadio.my_app___"
        );
    }

    #[test]
    fn object_name_rejects_empty_values() {
        assert!(matches!(
            SingleInstance::object_name("   "),
            Err(PlatformError::InvalidInput(_))
        ));
    }
}
