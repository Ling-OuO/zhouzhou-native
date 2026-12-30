use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, NO_ERROR, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};

use crate::error::PlatformError;
use crate::wide::{from_wide_nul, to_wide_null};

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// Current state of a per-user Run-key value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AutoStartStatus {
    Enabled { command: String },
    Disabled,
}

impl AutoStartStatus {
    pub fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled { .. })
    }
}

/// Explicit current-user startup registration under `HKCU\...\Run`.
///
/// Constructing this value does not modify the registry. Only `enable` or
/// `set_enabled(true, ...)` writes the Run value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutoStart {
    value_name: String,
}

impl AutoStart {
    pub fn new(value_name: impl Into<String>) -> Result<Self, PlatformError> {
        let value_name = value_name.into();
        if value_name.trim().is_empty() {
            return Err(PlatformError::InvalidInput(
                "Run value name must not be empty".into(),
            ));
        }
        if value_name.contains('\0') {
            return Err(PlatformError::InvalidInput(
                "Run value name must not contain NUL".into(),
            ));
        }
        if value_name.len() > 255 {
            return Err(PlatformError::InvalidInput(
                "Run value name is too long (max 255 bytes)".into(),
            ));
        }
        Ok(Self { value_name })
    }

    pub fn value_name(&self) -> &str {
        &self.value_name
    }

    /// Create/update the per-user Run value with a REG_SZ command.
    pub fn enable(&self, command: &str) -> Result<(), PlatformError> {
        if command.trim().is_empty() {
            return Err(PlatformError::InvalidInput(
                "autostart command must not be empty".into(),
            ));
        }
        if command.contains('\0') {
            return Err(PlatformError::InvalidInput(
                "autostart command must not contain NUL".into(),
            ));
        }

        let subkey = to_wide_null(RUN_SUBKEY);
        let value_name = to_wide_null(&self.value_name);
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if status != NO_ERROR {
            return Err(PlatformError::win32("RegCreateKeyExW", status.0));
        }
        let key = RegistryKey(key);

        let command_wide = to_wide_null(command);
        let command_bytes = unsafe {
            std::slice::from_raw_parts(
                command_wide.as_ptr() as *const u8,
                command_wide.len() * std::mem::size_of::<u16>(),
            )
        };
        let status = unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR(value_name.as_ptr()),
                None,
                REG_SZ,
                Some(command_bytes),
            )
        };
        if status != NO_ERROR {
            return Err(PlatformError::win32("RegSetValueExW", status.0));
        }
        Ok(())
    }

    /// Remove the per-user Run value. Missing key/value is treated as success.
    pub fn disable(&self) -> Result<(), PlatformError> {
        let subkey = to_wide_null(RUN_SUBKEY);
        let value_name = to_wide_null(&self.value_name);
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut key,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != NO_ERROR {
            return Err(PlatformError::win32("RegOpenKeyExW", status.0));
        }
        let key = RegistryKey(key);

        let status = unsafe { RegDeleteValueW(key.0, PCWSTR(value_name.as_ptr())) };
        if status == NO_ERROR || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(PlatformError::win32("RegDeleteValueW", status.0))
        }
    }

    /// Explicit switch helper. When disabled, `command` is ignored.
    pub fn set_enabled(&self, enabled: bool, command: &str) -> Result<(), PlatformError> {
        if enabled {
            self.enable(command)
        } else {
            self.disable()
        }
    }

    /// Read the current value without modifying it.
    pub fn status(&self) -> Result<AutoStartStatus, PlatformError> {
        let subkey = to_wide_null(RUN_SUBKEY);
        let value_name = to_wide_null(&self.value_name);
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        let mut value_type = REG_SZ;
        let mut byte_count = 0u32;
        let first = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                flags,
                Some(&mut value_type),
                None,
                Some(&mut byte_count),
            )
        };
        if first == ERROR_FILE_NOT_FOUND {
            return Ok(AutoStartStatus::Disabled);
        }
        if first != NO_ERROR && first != ERROR_MORE_DATA {
            return Err(reg_get_error(first));
        }

        let mut buffer = vec![0u16; ((byte_count as usize).div_ceil(2)).max(1)];
        let mut actual_bytes = byte_count;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                flags,
                Some(&mut value_type),
                Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut actual_bytes),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(AutoStartStatus::Disabled);
        }
        if status != NO_ERROR {
            return Err(reg_get_error(status));
        }

        let units = (actual_bytes as usize / 2).min(buffer.len());
        Ok(AutoStartStatus::Enabled {
            command: from_wide_nul(&buffer[..units]),
        })
    }
}

fn reg_get_error(status: WIN32_ERROR) -> PlatformError {
    PlatformError::win32("RegGetValueW", status.0)
}
