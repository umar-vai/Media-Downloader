//! Choose an area of the screen by dragging (the screen recorder's "Select area"): a dimmed,
//! topmost window over every screen; Escape or a right click cancels. Its own thread and
//! message loop, in physical pixels.

use std::sync::mpsc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetStockObject,
    InvalidateRect, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, Rectangle, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::screen::Region;

struct Drag {
    from: Option<POINT>,
    to: POINT,
    origin: POINT,
    done: Option<Option<Region>>,
}

static mut DRAG: Drag = Drag {
    from: None,
    to: POINT { x: 0, y: 0 },
    origin: POINT { x: 0, y: 0 },
    done: None,
};

fn point(l: LPARAM) -> POINT {
    POINT { x: (l & 0xFFFF) as i16 as i32, y: ((l >> 16) & 0xFFFF) as i16 as i32 }
}

fn rect_of(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

#[allow(static_mut_refs)]
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let d = unsafe { &mut DRAG };
    match msg {
        WM_LBUTTONDOWN => {
            d.from = Some(point(l));
            d.to = point(l);
            unsafe { SetCapture(hwnd) };
            0
        }
        WM_MOUSEMOVE => {
            if d.from.is_some() {
                d.to = point(l);
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            }
            0
        }
        WM_LBUTTONUP => {
            unsafe { ReleaseCapture() };
            if let Some(from) = d.from {
                let r = rect_of(from, point(l));
                d.done = Some(Some(Region {
                    x: r.left + d.origin.x,
                    y: r.top + d.origin.y,
                    w: r.right - r.left,
                    h: r.bottom - r.top,
                }));
                unsafe { DestroyWindow(hwnd) };
            }
            0
        }
        WM_RBUTTONUP => {
            d.done = Some(None);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_KEYDOWN if w == 0x1B => {
            d.done = Some(None);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_PAINT => unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut all: RECT = std::mem::zeroed();
            windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut all);
            let dim = CreateSolidBrush(0x0020_2020);
            FillRect(dc, &all, dim);
            DeleteObject(dim);
            if let Some(from) = d.from {
                let r = rect_of(from, d.to);
                // The chosen area in the key colour: fully clear.
                let clear = CreateSolidBrush(0x00FF_00FF);
                FillRect(dc, &r, clear);
                DeleteObject(clear);
                let pen = CreatePen(PS_SOLID, 2, 0x0000_7FFF);
                let old = SelectObject(dc, pen);
                let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                Rectangle(dc, r.left, r.top, r.right, r.bottom);
                SelectObject(dc, old);
                SelectObject(dc, old_brush);
                DeleteObject(pen);
            }
            EndPaint(hwnd, &ps);
            0
        },
        WM_DESTROY => {
            if d.done.is_none() {
                d.done = Some(None);
            }
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// Let the user drag out an area; `None` if they cancelled. Blocks: call off the UI thread.
#[allow(static_mut_refs)]
pub fn pick_region() -> Option<Region> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        DRAG = Drag { from: None, to: POINT { x: 0, y: 0 }, origin: POINT { x, y }, done: None };
        let class: Vec<u16> = "MediaDownloaderAreaPicker\0".encode_utf16().collect();
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            let _ = tx.send(None);
            return;
        }
        // Dimmed everywhere, clear (key colour) inside the area being chosen.
        SetLayeredWindowAttributes(hwnd, 0x00FF_00FF, 110, LWA_ALPHA | LWA_COLORKEY);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = tx.send(DRAG.done.take().flatten());
    });
    rx.recv().ok().flatten()
}
