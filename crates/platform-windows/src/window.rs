use std::mem::size_of;

use windows::core::BOOL;
use windows::Win32::Foundation::{GetLastError, SetLastError, HWND, LPARAM, NO_ERROR};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, FlashWindowEx, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    FLASHWINFO, FLASHW_ALL, FLASHW_TIMERNOFG, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE, SW_SHOW, WS_EX_TOPMOST,
};

use crate::error::PlatformError;
use crate::wide::from_wide_nul;

/// Lightweight wrapper around a Win32 top-level window handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowHandle(HWND);

impl WindowHandle {
    /// Construct from a non-zero raw HWND value.
    pub fn from_raw(raw: isize) -> Option<Self> {
        if raw == 0 {
            None
        } else {
            Some(Self(HWND(raw as *mut core::ffi::c_void)))
        }
    }

    /// Raw HWND value for interop with other Win32 layers.
    pub fn raw(self) -> isize {
        self.0 .0 as isize
    }

    /// Whether Windows still considers the handle a valid window.
    pub fn is_valid(self) -> bool {
        unsafe { IsWindow(Some(self.0)).as_bool() }
    }

    /// Minimized windows can still have the WS_VISIBLE style.
    pub fn is_minimized(self) -> bool {
        unsafe { IsIconic(self.0).as_bool() }
    }

    pub(crate) fn from_hwnd(hwnd: HWND) -> Self {
        Self(hwnd)
    }

    pub(crate) fn hwnd(self) -> HWND {
        self.0
    }
}

/// Criteria used to locate an existing top-level window.
///
/// All supplied criteria must match. At least one criterion is required.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowTarget {
    pub class_name: Option<String>,
    pub title: Option<String>,
    pub process_id: Option<u32>,
    pub visible_only: bool,
}

impl WindowTarget {
    pub fn new() -> Self {
        Self {
            class_name: None,
            title: None,
            process_id: None,
            visible_only: true,
        }
    }

    pub fn by_title(title: impl Into<String>) -> Self {
        Self::new().title(title)
    }

    pub fn by_class(class_name: impl Into<String>) -> Self {
        Self::new().class_name(class_name)
    }

    pub fn by_process(process_id: u32) -> Self {
        Self::new().process_id(process_id)
    }

    pub fn class_name(mut self, class_name: impl Into<String>) -> Self {
        self.class_name = Some(class_name.into());
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn process_id(mut self, process_id: u32) -> Self {
        self.process_id = Some(process_id);
        self
    }

    pub fn include_hidden(mut self) -> Self {
        self.visible_only = false;
        self
    }

    fn validate(&self) -> Result<(), PlatformError> {
        let has_criterion = self
            .class_name
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || self.title.as_deref().is_some_and(|value| !value.is_empty())
            || self.process_id.is_some();
        if !has_criterion {
            return Err(PlatformError::InvalidInput(
                "WindowTarget needs a non-empty class_name, title, or process_id".into(),
            ));
        }
        Ok(())
    }
}

impl Default for WindowTarget {
    fn default() -> Self {
        Self::new()
    }
}

/// Result of a best-effort foreground activation request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActivationOutcome {
    pub window: WindowHandle,
    pub restored_from_minimized: bool,
    pub show_requested: bool,
    pub foreground_api_succeeded: bool,
    pub foreground_confirmed: bool,
    pub flash_requested: bool,
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if length <= 0 {
        String::new()
    } else {
        from_wide_nul(&buffer[..length as usize])
    }
}

fn window_title(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied <= 0 {
        String::new()
    } else {
        from_wide_nul(&buffer[..copied as usize])
    }
}

fn matches_target(hwnd: HWND, target: &WindowTarget) -> bool {
    if target.visible_only && !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return false;
    }
    if let Some(process_id) = target.process_id {
        let mut window_process_id = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut window_process_id));
        }
        if window_process_id != process_id {
            return false;
        }
    }
    if let Some(class_name) = target.class_name.as_deref() {
        if !window_class_name(hwnd).eq_ignore_ascii_case(class_name) {
            return false;
        }
    }
    if let Some(title) = target.title.as_deref() {
        if window_title(hwnd) != title {
            return false;
        }
    }
    true
}

struct EnumContext<'a> {
    target: &'a WindowTarget,
    found: Option<HWND>,
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let context = unsafe { &mut *(lparam.0 as *mut EnumContext<'_>) };
    if matches_target(hwnd, context.target) {
        context.found = Some(hwnd);
        BOOL(0)
    } else {
        BOOL(1)
    }
}

/// Find the first top-level window matching `target`.
pub fn find_window(target: &WindowTarget) -> Result<Option<WindowHandle>, PlatformError> {
    target.validate()?;
    let mut context = EnumContext {
        target,
        found: None,
    };
    let result = unsafe {
        EnumWindows(
            Some(enum_window_proc),
            LPARAM((&mut context as *mut EnumContext<'_>) as isize),
        )
    };
    if let Some(hwnd) = context.found {
        return Ok(Some(WindowHandle::from_hwnd(hwnd)));
    }
    result.map_err(|error| PlatformError::from_windows_error("EnumWindows", error))?;
    Ok(None)
}

/// Restore and activate a known window.
pub fn activate_window(window: WindowHandle) -> Result<ActivationOutcome, PlatformError> {
    if !window.is_valid() {
        return Err(PlatformError::InvalidInput(
            "window handle is not a valid top-level window".into(),
        ));
    }

    unsafe {
        let hwnd = window.hwnd();
        let restored_from_minimized = IsIconic(hwnd).as_bool();
        let command = if restored_from_minimized {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(hwnd, command);

        let mut foreground_api_succeeded = SetForegroundWindow(hwnd).as_bool();
        if !foreground_api_succeeded {
            let foreground = GetForegroundWindow();
            let current_thread = GetCurrentThreadId();
            let foreground_thread = if foreground.0.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            let attached = foreground_thread != 0
                && foreground_thread != current_thread
                && AttachThreadInput(current_thread, foreground_thread, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            foreground_api_succeeded = SetForegroundWindow(hwnd).as_bool();
            if attached {
                let _ = AttachThreadInput(current_thread, foreground_thread, false);
            }
        }

        let foreground_confirmed = GetForegroundWindow() == hwnd;
        let mut flash_requested = false;
        if !foreground_confirmed {
            let flash = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            flash_requested = FlashWindowEx(&flash).as_bool();
        }

        Ok(ActivationOutcome {
            window,
            restored_from_minimized,
            show_requested: true,
            foreground_api_succeeded,
            foreground_confirmed,
            flash_requested,
        })
    }
}

/// Locate a window and try to bring it to the foreground.
///
/// Returns `Ok(None)` when no window matches.
pub fn activate_existing_window(
    target: &WindowTarget,
) -> Result<Option<ActivationOutcome>, PlatformError> {
    let Some(window) = find_window(target)? else {
        return Ok(None);
    };
    activate_window(window).map(Some)
}

/// Return the current foreground window, if any.
pub fn foreground_window() -> Option<WindowHandle> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        None
    } else {
        Some(WindowHandle::from_hwnd(hwnd))
    }
}

/// Set or clear `WS_EX_TOPMOST` and update Z-order without resizing or moving.
pub fn set_always_on_top(window: WindowHandle, enabled: bool) -> Result<(), PlatformError> {
    if !window.is_valid() {
        return Err(PlatformError::InvalidInput(
            "window handle is not a valid top-level window".into(),
        ));
    }

    unsafe {
        let hwnd = window.hwnd();
        let existing = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let updated = if enabled {
            existing | WS_EX_TOPMOST.0
        } else {
            existing & !WS_EX_TOPMOST.0
        };

        if updated != existing {
            SetLastError(NO_ERROR);
            let previous = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated as isize);
            if previous == 0 && GetLastError() != NO_ERROR {
                return Err(PlatformError::last_error("SetWindowLongPtrW"));
            }
        }

        let insert_after = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .map_err(|error| PlatformError::from_windows_error("SetWindowPos", error))
    }
}

/// Whether `WS_EX_TOPMOST` is set on `window`.
pub fn is_always_on_top(window: WindowHandle) -> Result<bool, PlatformError> {
    if !window.is_valid() {
        return Err(PlatformError::InvalidInput(
            "window handle is not a valid top-level window".into(),
        ));
    }
    let style = unsafe { GetWindowLongPtrW(window.hwnd(), GWL_EXSTYLE) as u32 };
    Ok(style & WS_EX_TOPMOST.0 != 0)
}

/// Toggle topmost state and return the resulting state.
pub fn toggle_always_on_top(window: WindowHandle) -> Result<bool, PlatformError> {
    let next = !is_always_on_top(window)?;
    set_always_on_top(window, next)?;
    Ok(next)
}

/// Toggle topmost on the current foreground window (PowerShell `pin.ps1` replacement).
pub fn set_foreground_window_always_on_top(enabled: bool) -> Result<WindowHandle, PlatformError> {
    let window = foreground_window().ok_or_else(|| {
        PlatformError::InvalidInput("there is no foreground window to pin".into())
    })?;
    set_always_on_top(window, enabled)?;
    Ok(window)
}
