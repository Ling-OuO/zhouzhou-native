//! Run explicitly on an interactive Windows desktop after building the demo binary.
use std::{
    mem::size_of,
    process::{Child, Command},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER},
        WindowsAndMessaging::{
            GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW, GUITHREADINFO, WM_APP,
            WM_CANCELMODE, WM_CLOSE, WM_LBUTTONUP, WM_RBUTTONUP,
        },
    },
};
use zhouzhou_platform_windows::{find_window, WindowTarget};

struct Demo(Child);
impl Drop for Demo {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "Timed out: {what}"
        );
        sleep(Duration::from_millis(60));
    }
    println!("ok: {what}");
}

#[test]
#[ignore = "requires Explorer and a built desktop demo"]
fn tray_round_trip() {
    let Some(exe) = std::env::var_os("ZHOUZHOU_TRAY_TEST_DEMO") else {
        return;
    };
    let mut demo = Demo(Command::new(exe).arg("--demo").spawn().unwrap());
    let title = "舟粥电台 · 原生控制台";
    let target = WindowTarget::by_process(demo.0.id()).title(title);
    let owner = WindowTarget::by_process(demo.0.id())
        .title(format!("ZhouzhouRadio.Tray · {title}"))
        .include_hidden();
    let visible = || find_window(&target).unwrap().is_some();
    wait_for("console displayed", visible);
    wait_for("tray owner created", || {
        find_window(&owner).unwrap().is_some()
    });
    let hwnd = HWND(find_window(&owner).unwrap().unwrap().raw() as *mut _);
    let main = HWND(find_window(&target).unwrap().unwrap().raw() as *mut _);
    let icon = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    wait_for("Explorer registered icon", || unsafe {
        Shell_NotifyIconGetRect(&icon).is_ok()
    });
    let post = |window, msg, value| unsafe {
        PostMessageW(Some(window), msg, WPARAM(1), LPARAM(value as isize)).unwrap()
    };
    post(main, WM_CLOSE, 0);
    wait_for("X hides window", || !visible());
    sleep(Duration::from_millis(400));
    assert!(demo.0.try_wait().unwrap().is_none());
    assert!(unsafe { Shell_NotifyIconGetRect(&icon) }.is_ok());
    post(hwnd, WM_APP + 0x41, WM_LBUTTONUP);
    wait_for("left click restored console", visible);
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let menu_open = || {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(tid, &mut info).unwrap() };
        info.hwndMenuOwner == hwnd
    };
    post(hwnd, WM_APP + 0x41, WM_RBUTTONUP);
    wait_for("right click opened native menu", menu_open);
    post(hwnd, WM_CANCELMODE, 0);
    wait_for("menu dismissed", || !menu_open());
    post(hwnd, WM_CLOSE, 0);
    wait_for("tray quit", || demo.0.try_wait().unwrap().is_some());
    wait_for("icon removed", || unsafe {
        Shell_NotifyIconGetRect(&icon).is_err()
    });
}
