use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetDpiForWindow, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
    DPI_AWARENESS_CONTEXT_UNAWARE, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
};

use crate::error::PlatformError;
use crate::window::WindowHandle;

/// Process/thread DPI awareness modes exposed by Win32.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DpiAwareness {
    Unaware,
    SystemAware,
    PerMonitorAware,
    PerMonitorAwareV2,
    UnawareGdiScaled,
    Unknown,
}

/// Opt the current process into Per-Monitor V2 DPI awareness.
///
/// Call this once, as early as possible during startup and before creating any
/// windows. If the process manifest or an earlier call already selected a
/// different awareness mode, Windows rejects the change and an error is returned.
pub fn enable_per_monitor_v2() -> Result<(), PlatformError> {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|error| PlatformError::from_windows_error("SetProcessDpiAwarenessContext", error))
}

/// Read the calling thread's current effective DPI awareness context.
pub fn current_thread_dpi_awareness() -> DpiAwareness {
    unsafe {
        let context = GetThreadDpiAwarenessContext();
        if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            .as_bool()
        {
            DpiAwareness::PerMonitorAwareV2
        } else if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE)
            .as_bool()
        {
            DpiAwareness::PerMonitorAware
        } else if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE)
            .as_bool()
        {
            DpiAwareness::SystemAware
        } else if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_UNAWARE).as_bool() {
            DpiAwareness::Unaware
        } else if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED)
            .as_bool()
        {
            DpiAwareness::UnawareGdiScaled
        } else {
            DpiAwareness::Unknown
        }
    }
}

/// Query the DPI of a valid top-level window.
pub fn dpi_for_window(window: WindowHandle) -> Result<u32, PlatformError> {
    if !window.is_valid() {
        return Err(PlatformError::InvalidInput(
            "window handle is not valid for DPI lookup".into(),
        ));
    }
    let dpi = unsafe { GetDpiForWindow(window.hwnd()) };
    if dpi == 0 {
        return Err(PlatformError::last_error("GetDpiForWindow"));
    }
    Ok(dpi)
}
