//! The recorder's own windows on the screen, each kind on a thread of its own with its own
//! message loop: so they answer at once, whatever the app's windows are doing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub trait Handler {
    /// `None`: as Windows does by itself.
    fn on(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT>;
}

thread_local!(static HANDLERS: RefCell<HashMap<isize, Rc<RefCell<dyn Handler>>>> = RefCell::default());

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let h = HANDLERS.try_with(|m| m.try_borrow().ok().and_then(|m| m.get(&(hwnd as isize)).cloned())).ok().flatten();
    // A message sent while another one is being answered goes to Windows.
    if let Some(h) = h
        && let Ok(mut h) = h.try_borrow_mut()
        && let Some(r) = h.on(hwnd, msg, w, l)
    {
        return r;
    }
    if msg == WM_NCDESTROY {
        let _ = HANDLERS.try_with(|m| m.try_borrow_mut().map(|mut m| m.remove(&(hwnd as isize))));
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A see-through window with nothing drawn yet, not shown until it is.
pub fn window(extra: u32, handler: Rc<RefCell<dyn Handler>>) -> HWND {
    static CLASS: Once = Once::new();
    let class = crate::win::wide("MediaDownloaderLayer");
    unsafe {
        let me = GetModuleHandleW(std::ptr::null());
        CLASS.call_once(|| {
            let c = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: me, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&c);
        });
        let title = crate::win::wide("Media Downloader recorder");
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | extra;
        let h = CreateWindowExW(style, class.as_ptr(), title.as_ptr(), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), me, std::ptr::null());
        HANDLERS.with(|m| m.borrow_mut().insert(h as isize, handler));
        h
    }
}

/// Until [`Thread`] ends it (or the thread quits by itself).
pub fn run() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let all: Vec<isize> = HANDLERS.with(|m| m.borrow().keys().copied().collect());
        for h in all {
            DestroyWindow(h as HWND);
        }
    }
}

pub fn quit() {
    unsafe { PostQuitMessage(0) };
}

/// A thread with windows; they go when it is dropped.
pub struct Thread(u32);

impl Thread {
    pub fn start(name: &str, work: impl FnOnce() + Send + 'static) -> Thread {
        let (tx, rx) = std::sync::mpsc::channel();
        let made = std::thread::Builder::new().name(name.into()).spawn(move || {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                PeekMessageW(&mut msg, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
                let _ = tx.send(GetCurrentThreadId());
            }
            work();
            run();
        });
        Thread(made.ok().and_then(|_| rx.recv().ok()).unwrap_or(0))
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { PostThreadMessageW(self.0, WM_QUIT, 0, 0) };
        }
    }
}

pub fn point(l: LPARAM) -> (i32, i32) {
    ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32)
}

pub fn cursor(id: windows_sys::core::PCWSTR) {
    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), id)) };
}
