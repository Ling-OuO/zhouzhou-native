use std::collections::VecDeque;
use std::marker::PhantomData;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, SetLastError, HINSTANCE, HWND, LPARAM, LRESULT, NO_ERROR, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowLongPtrW, LoadIconW,
    PeekMessageW, RegisterClassExW, RegisterWindowMessageW, SetWindowLongPtrW, TranslateMessage,
    UnregisterClassW, GWLP_USERDATA, HICON, IDI_APPLICATION, MSG, PM_REMOVE, WM_APP, WM_CLOSE,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::error::PlatformError;
use crate::wide::{copy_wide_z, to_wide_null};
use crate::window::WindowHandle;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenu, HMENU, LR_DEFAULTCOLOR,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CONTEXTMENU, WM_NULL,
};

struct OwnedIcon(HICON);
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

fn radio_icon() -> Result<OwnedIcon, PlatformError> {
    // The original 32x32 ICO contains a single image after the 6+16 byte directory.
    const ICO: &[u8] = include_bytes!("zhouzhou.ico");
    unsafe { CreateIconFromResourceEx(&ICO[22..], true, 0x30000, 0, 0, LR_DEFAULTCOLOR) }
        .map(OwnedIcon)
        .map_err(|e| PlatformError::from_windows_error("CreateIconFromResourceEx", e))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    Hide,
    Pin,
    Review,
    Queue,
    Editor,
    Overlay,
    Preview,
    Settings,
    Data,
    Quit,
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

impl TrayIcon {
    pub fn request_show(title: &str) -> bool {
        let target =
            crate::WindowTarget::by_title(format!("ZhouzhouRadio.Tray · {title}")).include_hidden();
        let Ok(Some(window)) = crate::find_window(&target) else {
            return false;
        };
        unsafe {
            PostMessageW(
                Some(window.hwnd()),
                TRAY_CALLBACK_MESSAGE,
                WPARAM(TRAY_ICON_ID as usize),
                LPARAM(WM_LBUTTONUP as isize),
            )
            .is_ok()
        }
    }

    pub fn menu(
        &self,
        visible: bool,
        pinned: bool,
        overlay_hidden: bool,
        pending: i32,
    ) -> Result<Option<TrayCommand>, PlatformError> {
        self.track_menu(visible, pinned, overlay_hidden, pending)
            .map_err(|e| PlatformError::from_windows_error("Tray menu", e))
    }

    fn track_menu(
        &self,
        visible: bool,
        pinned: bool,
        overlay_hidden: bool,
        pending: i32,
    ) -> windows::core::Result<Option<TrayCommand>> {
        use TrayCommand::*;
        let review = format!("待审核点歌（{pending}）");
        let entries = [
            (Show, "打开控制台"),
            (Hide, "隐藏到托盘"),
            (Pin, "控制台置顶"),
            (Review, review.as_str()),
            (Queue, "点歌队列"),
            (Editor, "叠层编辑"),
            (
                Overlay,
                if overlay_hidden {
                    "显示叠层"
                } else {
                    "隐藏叠层"
                },
            ),
            (Preview, "浏览器预览叠层"),
            (Settings, "直播设置"),
            (Data, "打开数据目录"),
            (Quit, "退出舟粥电台"),
        ];
        unsafe {
            let menu = Popup(CreatePopupMenu()?);
            for (i, &(cmd, label)) in entries.iter().enumerate() {
                if cmd == Hide && !visible {
                    continue;
                }
                if matches!(cmd, Review | Editor | Settings | Quit) {
                    AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null())?;
                }
                let flags = if cmd == Pin && pinned {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let wide = to_wide_null(label);
                AppendMenuW(menu.0, flags, i + 1, PCWSTR(wide.as_ptr()))?;
            }
            SetMenuDefaultItem(menu.0, 1, 0)?;
            let mut point = POINT::default();
            GetCursorPos(&mut point)?;
            // Foreground ownership lets clicking outside dismiss a notification-area menu.
            let _ = SetForegroundWindow(self.hwnd);
            let id = TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                self.hwnd,
                None,
            )
            .0;
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            Ok(entries.get((id - 1) as usize).map(|entry| entry.0))
        }
    }
}

const TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 0x41;
const TRAY_ICON_ID: u32 = 1;
static NEXT_CLASS_ID: AtomicU32 = AtomicU32::new(1);

/// Configuration for a real Shell_NotifyIcon tray icon.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrayConfig {
    tooltip: String,
    window_title: String,
    icon_handle: Option<isize>,
}

impl TrayConfig {
    pub fn new(tooltip: impl Into<String>) -> Self {
        Self {
            tooltip: tooltip.into(),
            window_title: "舟粥电台".to_owned(),
            icon_handle: None,
        }
    }

    pub fn with_window_title(mut self, title: impl Into<String>) -> Self {
        self.window_title = title.into();
        self
    }

    /// Supply a caller-owned HICON. The crate does not destroy caller icons.
    pub fn with_icon_handle(mut self, icon_handle: isize) -> Self {
        self.icon_handle = Some(icon_handle);
        self
    }

    pub fn tooltip(&self) -> &str {
        &self.tooltip
    }
}

/// Events collected from the tray icon's hidden window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrayEvent {
    LeftClick,
    RightClick,
    DoubleClick,
    OtherMouse(u32),
    CloseRequested,
    TaskbarRestarted { re_added: bool },
}

struct TrayState {
    notification: NOTIFYICONDATAW,
    taskbar_created_message: u32,
    events: VecDeque<TrayEvent>,
    needs_readd: bool,
    added: bool,
}

/// Hidden-window-backed system tray icon using real Win32 Shell APIs.
///
/// Create, pump, update, and drop on the same UI thread.
pub struct TrayIcon {
    hwnd: HWND,
    hinstance: HINSTANCE,
    class_name: Vec<u16>,
    state: *mut TrayState,
    _owned_icon: Option<OwnedIcon>,
    _ui_thread: PhantomData<Rc<()>>,
}

impl TrayIcon {
    pub fn new(config: TrayConfig) -> Result<Self, PlatformError> {
        if config.icon_handle == Some(0) {
            return Err(PlatformError::InvalidInput(
                "tray icon handle must not be zero".into(),
            ));
        }

        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|error| PlatformError::from_windows_error("GetModuleHandleW", error))?;
        let hinstance = HINSTANCE(hmodule.0);
        let owned_icon = if config.icon_handle.is_none() {
            radio_icon().ok()
        } else {
            None
        };
        let icon = match config.icon_handle {
            Some(raw) => HICON(raw as *mut core::ffi::c_void),
            None if owned_icon.is_some() => owned_icon.as_ref().unwrap().0,
            None => unsafe { LoadIconW(None, IDI_APPLICATION) }
                .map_err(|error| PlatformError::from_windows_error("LoadIconW", error))?,
        };

        let sequence = NEXT_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name_string = format!("ZhouzhouRadio.Tray.{}.{}", std::process::id(), sequence);
        let class_name = to_wide_null(&class_name_string);
        let window_title = to_wide_null(&format!("ZhouzhouRadio.Tray · {}", config.window_title));

        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_window_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..WNDCLASSEXW::default()
        };
        if unsafe { RegisterClassExW(&window_class) } == 0 {
            return Err(PlatformError::last_error("RegisterClassExW"));
        }

        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(window_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        } {
            Ok(hwnd) => hwnd,
            Err(error) => {
                let failure = PlatformError::from_windows_error("CreateWindowExW", error);
                unsafe {
                    let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinstance));
                }
                return Err(failure);
            }
        };

        let taskbar_name = to_wide_null("TaskbarCreated");
        let taskbar_created_message =
            unsafe { RegisterWindowMessageW(PCWSTR(taskbar_name.as_ptr())) };
        if taskbar_created_message == 0 {
            let failure = PlatformError::last_error("RegisterWindowMessageW");
            unsafe {
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinstance));
            }
            return Err(failure);
        }

        let mut notification = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_CALLBACK_MESSAGE,
            hIcon: icon,
            ..NOTIFYICONDATAW::default()
        };
        copy_wide_z(&mut notification.szTip, &config.tooltip);

        let state = Box::into_raw(Box::new(TrayState {
            notification,
            taskbar_created_message,
            events: VecDeque::new(),
            needs_readd: false,
            added: false,
        }));

        unsafe {
            SetLastError(NO_ERROR);
            let previous = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            if previous == 0 && GetLastError() != NO_ERROR {
                let failure = PlatformError::last_error("SetWindowLongPtrW");
                drop(Box::from_raw(state));
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinstance));
                return Err(failure);
            }
        }

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &notification).as_bool() };
        if !added {
            let failure = PlatformError::last_error("Shell_NotifyIconW(NIM_ADD)");
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state));
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinstance));
            }
            return Err(failure);
        }

        unsafe {
            (*state).added = true;
        }

        Ok(Self {
            hwnd,
            hinstance,
            class_name,
            state,
            _owned_icon: owned_icon,
            _ui_thread: PhantomData,
        })
    }

    /// The hidden callback window (useful for diagnostics or message posting).
    pub fn window_handle(&self) -> WindowHandle {
        WindowHandle::from_hwnd(self.hwnd)
    }

    /// Callback message id delivered for mouse events.
    pub fn callback_message(&self) -> u32 {
        TRAY_CALLBACK_MESSAGE
    }

    pub fn is_added(&self) -> bool {
        unsafe { (*self.state).added }
    }

    /// Update the tooltip with `Shell_NotifyIconW(NIM_MODIFY)`.
    pub fn set_tooltip(&mut self, tooltip: &str) -> Result<(), PlatformError> {
        unsafe {
            let state = &mut *self.state;
            let mut updated = state.notification;
            updated.uFlags = NIF_TIP;
            copy_wide_z(&mut updated.szTip, tooltip);
            if !Shell_NotifyIconW(NIM_MODIFY, &updated).as_bool() {
                return Err(PlatformError::last_error("Shell_NotifyIconW(NIM_MODIFY)"));
            }
            state.notification.szTip = updated.szTip;
            Ok(())
        }
    }

    /// Remove the icon idempotently. Dropping also calls this if still present.
    pub fn remove(&mut self) -> Result<(), PlatformError> {
        unsafe {
            let state = &mut *self.state;
            if !state.added {
                return Ok(());
            }
            if !Shell_NotifyIconW(NIM_DELETE, &state.notification).as_bool() {
                return Err(PlatformError::last_error("Shell_NotifyIconW(NIM_DELETE)"));
            }
            state.added = false;
            Ok(())
        }
    }

    /// Dispatch queued messages for the hidden tray window and return tray events.
    pub fn pump_messages(&mut self) -> Vec<TrayEvent> {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, Some(self.hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        let mut events = Vec::new();
        unsafe {
            let state = &mut *self.state;
            if state.needs_readd {
                state.needs_readd = false;
                let readded = Shell_NotifyIconW(NIM_ADD, &state.notification).as_bool();
                state.added = readded;
                events.push(TrayEvent::TaskbarRestarted { re_added: readded });
            }
            events.extend(state.events.drain(..));
        }
        events
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.state.is_null() {
            return;
        }
        unsafe {
            let state = &mut *self.state;
            if state.added {
                let _ = Shell_NotifyIconW(NIM_DELETE, &state.notification);
                state.added = false;
            }
            let _ = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.hinstance));
            drop(Box::from_raw(self.state));
        }
        self.state = std::ptr::null_mut();
    }
}

unsafe extern "system" fn tray_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayState;
    if !state_pointer.is_null() {
        let state = unsafe { &mut *state_pointer };
        if message == TRAY_CALLBACK_MESSAGE {
            let mouse_message = (lparam.0 as u32) & 0xFFFF;
            let event = match mouse_message {
                WM_LBUTTONUP => TrayEvent::LeftClick,
                WM_RBUTTONUP | WM_CONTEXTMENU => TrayEvent::RightClick,
                WM_LBUTTONDBLCLK => TrayEvent::DoubleClick,
                other => TrayEvent::OtherMouse(other),
            };
            state.events.push_back(event);
            return LRESULT(0);
        }
        if state.taskbar_created_message != 0 && message == state.taskbar_created_message {
            state.needs_readd = true;
            return LRESULT(0);
        }
        if message == WM_CLOSE {
            state.events.push_back(TrayEvent::CloseRequested);
            return LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
