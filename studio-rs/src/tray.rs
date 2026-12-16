//! Close to tray: while LCD Studio feeds the screen (live values, page rotation), closing the window hides it and
//! leaves an icon in the notification area. Left-click opens the window again; right-click offers Open / Quit.
//! Plain Win32 (Shell_NotifyIconW) on its own thread with a message-only window; no extra dependencies.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::hid::wide;

const WM_TRAY: u32 = WM_APP + 1; // icon events
const WM_ADD: u32 = WM_APP + 2; // show the icon
const WM_DEL: u32 = WM_APP + 3; // remove the icon
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;

static APP: AtomicIsize = AtomicIsize::new(0); // the LCD Studio window
static TRAY: AtomicIsize = AtomicIsize::new(0); // our message-only window
static ICON: AtomicIsize = AtomicIsize::new(0);
static QUIT: AtomicBool = AtomicBool::new(false);
static TOLD: AtomicBool = AtomicBool::new(false);
static STARTED: OnceLock<()> = OnceLock::new();

/// The user chose Quit in the tray menu: the next close request really closes.
pub fn quitting() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// Hide the main window and show the tray icon. `rgba` is the app icon (w×h RGBA) for the tray.
pub fn hide(rgba: &[u8], w: u32, h: u32) {
    unsafe {
        let app = find_app_window();
        if app.is_null() {
            return;
        }
        APP.store(app as isize, Ordering::Relaxed);
        if ICON.load(Ordering::Relaxed) == 0 {
            ICON.store(make_icon(rgba, w, h) as isize, Ordering::Relaxed);
        }
        STARTED.get_or_init(|| {
            std::thread::spawn(|| run());
        });
        for _ in 0..100 {
            if TRAY.load(Ordering::Relaxed) != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        PostMessageW(TRAY.load(Ordering::Relaxed) as HWND, WM_ADD, 0, 0);
        ShowWindow(app, SW_HIDE);
    }
}

/// Remove the tray icon (on exit).
pub fn remove() {
    let t = TRAY.load(Ordering::Relaxed);
    if t != 0 {
        unsafe { del_icon(t as HWND) };
    }
}

unsafe fn find_app_window() -> HWND {
    unsafe {
        let title = wide("LCD Studio");
        let mut h = FindWindowW(std::ptr::null(), title.as_ptr());
        while !h.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == GetCurrentProcessId() {
                return h;
            }
            h = FindWindowExW(std::ptr::null_mut(), h, std::ptr::null(), title.as_ptr());
        }
        std::ptr::null_mut()
    }
}

unsafe fn make_icon(rgba: &[u8], w: u32, h: u32) -> HICON {
    unsafe {
        let mut bgra = rgba.to_vec();
        for p in bgra.chunks_mut(4) {
            p.swap(0, 2);
        }
        let and_mask = vec![0u8; ((w as usize + 15) / 16 * 2) * h as usize];
        CreateIcon(GetModuleHandleW(std::ptr::null()), w as i32, h as i32, 1, 32, and_mask.as_ptr(), bgra.as_ptr())
    }
}

fn copy(dst: &mut [u16], s: &str) {
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().chain(std::iter::once(0))) {
        *d = c;
    }
}

unsafe fn data(tray: HWND) -> NOTIFYICONDATAW {
    unsafe {
        let mut d: NOTIFYICONDATAW = std::mem::zeroed();
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = tray;
        d.uID = 1;
        d
    }
}

unsafe fn add_icon(tray: HWND) {
    unsafe {
        let mut d = data(tray);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = ICON.load(Ordering::Relaxed) as HICON;
        copy(&mut d.szTip, "LCD Studio: still feeding the screen. Click to open, right-click to quit.");
        if !TOLD.swap(true, Ordering::Relaxed) {
            d.uFlags |= NIF_INFO;
            d.dwInfoFlags = NIIF_INFO;
            copy(&mut d.szInfoTitle, "LCD Studio keeps running");
            copy(&mut d.szInfo, "The screen still gets live values and page rotation. Click the icon to open; right-click to quit.");
        }
        Shell_NotifyIconW(NIM_ADD, &d);
    }
}

unsafe fn del_icon(tray: HWND) {
    unsafe {
        let d = data(tray);
        Shell_NotifyIconW(NIM_DELETE, &d);
    }
}

unsafe fn open_app(tray: HWND) {
    unsafe {
        del_icon(tray);
        let app = APP.load(Ordering::Relaxed) as HWND;
        if !app.is_null() {
            ShowWindow(app, SW_SHOW);
            ShowWindow(app, SW_RESTORE);
            SetForegroundWindow(app);
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ADD => add_icon(h),
            WM_DEL => del_icon(h),
            WM_TRAY => match l as u32 & 0xFFFF {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => open_app(h),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let m = CreatePopupMenu();
                    AppendMenuW(m, MF_STRING, ID_OPEN, wide("Open LCD Studio").as_ptr());
                    AppendMenuW(m, MF_STRING, ID_QUIT, wide("Quit (the screen stops getting live values)").as_ptr());
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(h); // so the menu closes when clicking elsewhere
                    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, std::ptr::null());
                    DestroyMenu(m);
                    match cmd as usize {
                        ID_OPEN => open_app(h),
                        ID_QUIT => {
                            QUIT.store(true, Ordering::Relaxed);
                            open_app(h);
                            PostMessageW(APP.load(Ordering::Relaxed) as HWND, WM_CLOSE, 0, 0);
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}

fn run() {
    unsafe {
        let class = wide("LCDStudioTray");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(std::ptr::null()), lpszClassName: class.as_ptr(),
                             ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(),
                                wc.hInstance, std::ptr::null());
        if h.is_null() {
            return;
        }
        TRAY.store(h as isize, Ordering::Relaxed);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
