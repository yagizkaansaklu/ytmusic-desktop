//! Windows DWM polish, zero-flash background painting, and single-instance
//! activation support.

#![cfg(windows)]

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use std::time::Duration;
use tao::event_loop::EventLoopProxy;
use windows::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HBRUSH, HDC};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetClientRect, GetWindowThreadProcessId, IsIconic,
    PostMessageW, RegisterWindowMessageW, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
    WM_ERASEBKGND, WM_NCDESTROY,
};
use windows::core::PCWSTR;

pub const WINDOW_CLASS_NAME: &str = "YTMusicDesktopWindow";
const SINGLE_INSTANCE_MUTEX: &str = "Local\\YTMusicDesktop.SingleInstance.v1";
const ACTIVATE_MESSAGE_NAME: &str = "YTMusicDesktop.Activate.v1";
const WINDOW_SUBCLASS_ID: usize = 1;
const ACTIVATE_RETRY_ATTEMPTS: usize = 10;
const ACTIVATE_RETRY_DELAY: Duration = Duration::from_millis(50);

static ACTIVATE_MSG_ID: OnceLock<u32> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn activate_message_id() -> u32 {
    *ACTIVATE_MSG_ID.get_or_init(|| {
        let wide = to_wide(ACTIVATE_MESSAGE_NAME);
        unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
    })
}

/// Holds the named Win32 mutex for the lifetime of the primary instance.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Attempts to claim single-instance ownership.
    ///
    /// Returns `Some(guard)` if this process is the primary instance.
    /// Returns `None` if another instance is already running (after signaling
    /// that existing instance to show and focus itself).
    pub fn acquire_or_activate_existing() -> Option<Self> {
        let mutex_wide = to_wide(SINGLE_INSTANCE_MUTEX);
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_wide.as_ptr())) }.ok()?;
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

        if already_exists {
            let _ = unsafe { CloseHandle(handle) };
            signal_existing_instance();
            return None;
        }

        Some(Self { handle })
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

fn signal_existing_instance() {
    let class_wide = to_wide(WINDOW_CLASS_NAME);
    let mut existing_hwnd = HWND(std::ptr::null_mut());

    // The primary process may still be initializing its window right after
    // acquiring the mutex (e.g. fast double-click launch).
    for attempt in 0..ACTIVATE_RETRY_ATTEMPTS {
        if let Ok(found) = unsafe { FindWindowW(PCWSTR(class_wide.as_ptr()), PCWSTR::null()) }
            && !found.0.is_null()
        {
            existing_hwnd = found;
            break;
        }
        if attempt + 1 < ACTIVATE_RETRY_ATTEMPTS {
            std::thread::sleep(ACTIVATE_RETRY_DELAY);
        }
    }

    if existing_hwnd.0.is_null() {
        return;
    }

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(existing_hwnd, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let msg = activate_message_id();
        let _ = PostMessageW(Some(existing_hwnd), msg, WPARAM(0), LPARAM(0));
    }
}

/// Applies Windows 11 DWM attributes for a seamless dark frameless window:
/// - Immersive dark mode
/// - Native rounded corners (auto-squared when maximized by Windows DWM)
/// - Dark `#1F1F1F` hairline border (eliminates Win11 top white 1px artifact)
/// - Dark `#030303` caption color matching YouTube Music
pub fn configure_frameless_dwm(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut c_void);

    unsafe {
        let dark_mode: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_mode).cast::<c_void>(),
            size_of::<i32>() as u32,
        );

        let corner_pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner_pref).cast::<c_void>(),
            size_of_val(&corner_pref) as u32,
        );

        // COLORREF is 0x00BBGGRR: #1F1F1F and #030303 are identical in RGB/BGR.
        let border_color: u32 = 0x001F_1F1F;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_color).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        let caption_color: u32 = 0x0003_0303;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_color).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Restores (if minimized/hidden) and brings the window to the foreground.
pub fn bring_to_foreground(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut c_void);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

struct SubclassState<T: 'static> {
    bg_brush: HBRUSH,
    activate_msg: u32,
    proxy: EventLoopProxy<T>,
    on_activate: fn() -> T,
}

/// Installs a zero-allocation `SetWindowSubclass` hook (without touching
/// `WM_NCCALCSIZE`, which `tao` already manages for taskbar-safe maximize and
/// shadows):
/// - Paints `#030303` on `WM_ERASEBKGND` so fast resizes never flash white.
/// - Forwards single-instance activation messages into the `tao` event loop.
pub fn install_window_hook<T: 'static>(
    raw_hwnd: isize,
    proxy: EventLoopProxy<T>,
    on_activate: fn() -> T,
) {
    let hwnd = HWND(raw_hwnd as *mut c_void);
    let activate_msg = activate_message_id();

    unsafe {
        let bg_brush = CreateSolidBrush(COLORREF(0x0003_0303));
        let state = Box::new(SubclassState {
            bg_brush,
            activate_msg,
            proxy,
            on_activate,
        });
        let raw_ptr = Box::into_raw(state);

        if !SetWindowSubclass(
            hwnd,
            Some(window_subclass_proc::<T>),
            WINDOW_SUBCLASS_ID,
            raw_ptr as usize,
        )
        .as_bool()
        {
            let boxed = Box::from_raw(raw_ptr);
            let _ = DeleteObject(boxed.bg_brush.into());
        }
    }
}

unsafe extern "system" fn window_subclass_proc<T: 'static>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    if ref_data == 0 {
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = ref_data as *mut SubclassState<T>;
    let state = unsafe { &*state_ptr };

    if msg == WM_ERASEBKGND {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
            let hdc = HDC(wparam.0 as *mut c_void);
            unsafe {
                FillRect(hdc, &rect, state.bg_brush);
            }
            return LRESULT(1);
        }
    } else if msg == state.activate_msg && state.activate_msg != 0 {
        let _ = state.proxy.send_event((state.on_activate)());
        return LRESULT(0);
    } else if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(window_subclass_proc::<T>), uid_subclass);
            let boxed = Box::from_raw(state_ptr);
            let _ = DeleteObject(boxed.bg_brush.into());
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
