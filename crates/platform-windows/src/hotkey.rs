use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::{BitOr, BitOrAssign};
use std::rc::Rc;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_NOREMOVE, PM_REMOVE, WM_HOTKEY,
};

use crate::window::WindowHandle;

const MAX_APPLICATION_HOTKEY_ID: i32 = 0xBFFF;
const KNOWN_MODIFIER_MASK: u32 = 0x400F;
const VIRTUAL_KEY_F1: u32 = 0x70;

/// Win32 hotkey modifier bits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct HotkeyModifiers(u32);

impl HotkeyModifiers {
    pub const NONE: Self = Self(0);
    pub const ALT: Self = Self(MOD_ALT.0);
    pub const CONTROL: Self = Self(MOD_CONTROL.0);
    pub const SHIFT: Self = Self(MOD_SHIFT.0);
    pub const WIN: Self = Self(MOD_WIN.0);
    pub const NOREPEAT: Self = Self(MOD_NOREPEAT.0);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    fn win32(self) -> HOT_KEY_MODIFIERS {
        HOT_KEY_MODIFIERS(self.0)
    }
}

impl BitOr for HotkeyModifiers {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for HotkeyModifiers {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// A virtual-key plus modifier combination.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Hotkey {
    pub virtual_key: u32,
    pub modifiers: HotkeyModifiers,
}

impl Hotkey {
    pub const fn new(virtual_key: u32, modifiers: HotkeyModifiers) -> Self {
        Self {
            virtual_key,
            modifiers,
        }
    }

    /// Build an unmodified function key (`F1`..=`F24`).
    pub const fn function_key(index: u8) -> Option<Self> {
        if index >= 1 && index <= 24 {
            Some(Self::new(
                VIRTUAL_KEY_F1 + index as u32 - 1,
                HotkeyModifiers::NONE,
            ))
        } else {
            None
        }
    }

    fn validate(self) -> Result<(), &'static str> {
        if self.virtual_key == 0 || self.virtual_key > 0xFE {
            return Err("virtual_key must be in 0x01..=0xFE");
        }
        if self.modifiers.bits() & !KNOWN_MODIFIER_MASK != 0 {
            return Err("modifiers contain unsupported bits");
        }
        Ok(())
    }
}

/// Application hotkey identifier passed to Win32 and returned in events.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct HotkeyId(pub i32);

impl HotkeyId {
    pub const fn raw(self) -> i32 {
        self.0
    }
}

/// Structured failure surfaced by registration/unregistration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HotkeyError {
    InvalidHotkey {
        hotkey: Hotkey,
        reason: &'static str,
    },
    InvalidWindow,
    IdExhausted,
    AlreadyRegistered {
        hotkey: Hotkey,
        id: HotkeyId,
    },
    RegistrationFailed {
        hotkey: Hotkey,
        code: u32,
        message: String,
    },
    UnregistrationFailed {
        id: HotkeyId,
        code: u32,
        message: String,
    },
    NotRegistered {
        id: HotkeyId,
    },
}

impl HotkeyError {
    /// Win32 error code for registration/unregistration failures.
    pub fn code(&self) -> Option<u32> {
        match self {
            Self::RegistrationFailed { code, .. } | Self::UnregistrationFailed { code, .. } => {
                Some(*code)
            }
            _ => None,
        }
    }

    pub fn hotkey(&self) -> Option<Hotkey> {
        match self {
            Self::InvalidHotkey { hotkey, .. }
            | Self::AlreadyRegistered { hotkey, .. }
            | Self::RegistrationFailed { hotkey, .. } => Some(*hotkey),
            _ => None,
        }
    }
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHotkey { reason, .. } => write!(formatter, "invalid hotkey: {reason}"),
            Self::InvalidWindow => write!(formatter, "hotkey target window is not valid"),
            Self::IdExhausted => write!(formatter, "application hotkey id space exhausted"),
            Self::AlreadyRegistered { id, .. } => {
                write!(formatter, "hotkey is already registered as id {}", id.0)
            }
            Self::RegistrationFailed { code, message, .. } => write!(
                formatter,
                "RegisterHotKey failed (Win32 error {code}): {message}"
            ),
            Self::UnregistrationFailed {
                id, code, message, ..
            } => write!(
                formatter,
                "UnregisterHotKey({}) failed (Win32 error {code}): {message}",
                id.0
            ),
            Self::NotRegistered { id } => {
                write!(formatter, "hotkey id {} is not registered", id.0)
            }
        }
    }
}

impl std::error::Error for HotkeyError {}

/// Decoded `WM_HOTKEY` event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HotkeyEvent {
    pub id: HotkeyId,
    pub hotkey: Option<Hotkey>,
    pub modifiers: HotkeyModifiers,
    pub virtual_key: u32,
}

#[derive(Clone, Copy)]
struct Registration {
    hotkey: Hotkey,
    window: Option<WindowHandle>,
}

/// Owns Win32 hotkey registrations and reports failures without panicking.
///
/// This type is intentionally `!Send + !Sync`: `UnregisterHotKey` must happen
/// on the thread that registered the hotkey when `HWND` is null.
pub struct HotkeyManager {
    registrations: HashMap<HotkeyId, Registration>,
    next_id: i32,
    last_error: Option<HotkeyError>,
    _ui_thread: PhantomData<Rc<()>>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self {
            registrations: HashMap::new(),
            next_id: 1,
            last_error: None,
            _ui_thread: PhantomData,
        }
    }

    /// Most recent registration/validation failure, for UI feedback.
    pub fn last_error(&self) -> Option<&HotkeyError> {
        self.last_error.as_ref()
    }

    pub fn take_last_error(&mut self) -> Option<HotkeyError> {
        self.last_error.take()
    }

    pub fn clear_last_error(&mut self) {
        self.last_error = None;
    }

    pub fn is_registered(&self, id: HotkeyId) -> bool {
        self.registrations.contains_key(&id)
    }

    pub fn registrations(&self) -> impl Iterator<Item = (HotkeyId, Hotkey)> + '_ {
        self.registrations
            .iter()
            .map(|(id, registration)| (*id, registration.hotkey))
    }

    /// Register a global hotkey delivered to the calling thread's message queue.
    pub fn register(&mut self, hotkey: Hotkey) -> Result<HotkeyId, HotkeyError> {
        self.register_internal(hotkey, None)
    }

    /// Register a global hotkey delivered to `window` as `WM_HOTKEY`.
    pub fn register_for_window(
        &mut self,
        hotkey: Hotkey,
        window: WindowHandle,
    ) -> Result<HotkeyId, HotkeyError> {
        if !window.is_valid() {
            let error = HotkeyError::InvalidWindow;
            self.last_error = Some(error.clone());
            return Err(error);
        }
        self.register_internal(hotkey, Some(window))
    }

    fn register_internal(
        &mut self,
        hotkey: Hotkey,
        window: Option<WindowHandle>,
    ) -> Result<HotkeyId, HotkeyError> {
        if let Err(reason) = hotkey.validate() {
            let error = HotkeyError::InvalidHotkey { hotkey, reason };
            self.last_error = Some(error.clone());
            return Err(error);
        }
        if let Some((id, _)) = self
            .registrations
            .iter()
            .find(|(_, registration)| registration.hotkey == hotkey)
        {
            let error = HotkeyError::AlreadyRegistered { hotkey, id: *id };
            self.last_error = Some(error.clone());
            return Err(error);
        }

        let id = self.allocate_id().ok_or(HotkeyError::IdExhausted)?;
        if window.is_none() {
            // Ensure the calling thread has a message queue before using hWnd = null.
            let mut message = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                RegisterHotKey(None, id.0, hotkey.modifiers.win32(), hotkey.virtual_key).map_err(
                    |error| {
                        let (code, message) = split_windows_error(error);
                        let failure = HotkeyError::RegistrationFailed {
                            hotkey,
                            code,
                            message,
                        };
                        self.last_error = Some(failure.clone());
                        failure
                    },
                )?;
            }
        } else {
            unsafe {
                RegisterHotKey(
                    window.map(WindowHandle::hwnd),
                    id.0,
                    hotkey.modifiers.win32(),
                    hotkey.virtual_key,
                )
                .map_err(|error| {
                    let (code, message) = split_windows_error(error);
                    let failure = HotkeyError::RegistrationFailed {
                        hotkey,
                        code,
                        message,
                    };
                    self.last_error = Some(failure.clone());
                    failure
                })?;
            }
        }

        self.registrations
            .insert(id, Registration { hotkey, window });
        self.last_error = None;
        Ok(id)
    }

    fn allocate_id(&mut self) -> Option<HotkeyId> {
        let start = self.next_id.clamp(1, MAX_APPLICATION_HOTKEY_ID);
        let mut candidate = start;
        loop {
            let id = HotkeyId(candidate);
            if !self.registrations.contains_key(&id) {
                self.next_id = if candidate == MAX_APPLICATION_HOTKEY_ID {
                    1
                } else {
                    candidate + 1
                };
                return Some(id);
            }
            candidate += 1;
            if candidate > MAX_APPLICATION_HOTKEY_ID {
                candidate = 1;
            }
            if candidate == start {
                return None;
            }
        }
    }

    /// Unregister one hotkey. A failed call leaves the registration tracked.
    pub fn unregister(&mut self, id: HotkeyId) -> Result<(), HotkeyError> {
        let Some(registration) = self.registrations.get(&id).copied() else {
            let error = HotkeyError::NotRegistered { id };
            self.last_error = Some(error.clone());
            return Err(error);
        };
        unsafe {
            UnregisterHotKey(registration.window.map(WindowHandle::hwnd), id.0).map_err(
                |error| {
                    let (code, message) = split_windows_error(error);
                    let failure = HotkeyError::UnregistrationFailed { id, code, message };
                    self.last_error = Some(failure.clone());
                    failure
                },
            )?;
        }
        self.registrations.remove(&id);
        self.last_error = None;
        Ok(())
    }

    /// Unregister every tracked hotkey, returning any per-hotkey failures.
    pub fn unregister_all(&mut self) -> Vec<HotkeyError> {
        let ids: Vec<HotkeyId> = self.registrations.keys().copied().collect();
        ids.into_iter()
            .filter_map(|id| self.unregister(id).err())
            .collect()
    }

    /// Drain `WM_HOTKEY` messages from this thread's queue.
    ///
    /// Messages targeted at an `HWND` are forwarded through `DispatchMessageW`;
    /// only null-HWND registrations become returned `HotkeyEvent`s.
    pub fn pump_thread_events(&mut self) -> Vec<HotkeyEvent> {
        let mut events = Vec::new();
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool() {
                if !message.hwnd.0.is_null() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                    continue;
                }

                let id = HotkeyId(message.wParam.0 as i32);
                let raw_lparam = message.lParam.0 as u32;
                let modifiers = HotkeyModifiers(raw_lparam & 0xFFFF);
                let virtual_key = (raw_lparam >> 16) & 0xFFFF;
                let hotkey = self
                    .registrations
                    .get(&id)
                    .filter(|registration| registration.window.is_none())
                    .map(|registration| registration.hotkey);
                if hotkey.is_some() {
                    events.push(HotkeyEvent {
                        id,
                        hotkey,
                        modifiers,
                        virtual_key,
                    });
                }
            }
        }
        events
    }
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        for (id, registration) in self.registrations.drain() {
            unsafe {
                let _ = UnregisterHotKey(registration.window.map(WindowHandle::hwnd), id.0);
            }
        }
    }
}

fn split_windows_error(error: windows::core::Error) -> (u32, String) {
    let raw = error.code().0 as u32;
    let code = if raw & 0xFFFF_0000 == 0x8007_0000 {
        raw & 0xFFFF
    } else {
        raw
    };
    (code, error.message().to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Hotkey, HotkeyError, HotkeyModifiers};

    #[test]
    fn function_keys_map_to_windows_virtual_keys() {
        assert_eq!(Hotkey::function_key(1).unwrap().virtual_key, 0x70);
        assert_eq!(Hotkey::function_key(24).unwrap().virtual_key, 0x87);
        assert!(Hotkey::function_key(0).is_none());
        assert!(Hotkey::function_key(25).is_none());
    }

    #[test]
    fn invalid_hotkeys_are_rejected() {
        let zero = Hotkey::new(0, HotkeyModifiers::NONE);
        assert!(matches!(
            zero.validate(),
            Err(reason) if reason.contains("virtual_key")
        ));
        let unknown = Hotkey::new(0x41, HotkeyModifiers(0x8000));
        assert!(matches!(
            unknown.validate(),
            Err(reason) if reason.contains("modifiers")
        ));

        let mut manager = super::HotkeyManager::new();
        let invalid = Hotkey::new(0, HotkeyModifiers::NONE);
        assert!(matches!(
            manager.register(invalid),
            Err(HotkeyError::InvalidHotkey { .. })
        ));
    }
}
