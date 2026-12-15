//! The recording area's frame (the screen recorder's "Select area..."): a border just outside the
//! chosen area and a bar on its edge, always on top, so it is plain what is recorded. Drag the
//! bar or the border to move the area, also while recording; the frame itself is never in the
//! recording (it lies outside the area, and Windows leaves it out of screen captures). Its own
//! thread and message loop, in physical pixels.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreateFontW, CreateRectRgn, CreateSolidBrush, DT_CENTER, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT, RGN_DIFF,
    RGN_OR, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::screen::Region;

/// The border's width and the bar's height, in pixels.
const B: i32 = 4;
const BAR: i32 = 26;

/// One frame at a time (the screen recorder has one area).
static HWND_AT: AtomicIsize = AtomicIsize::new(0);
static RECORDING: AtomicBool = AtomicBool::new(false);
static MOVED: AtomicBool = AtomicBool::new(false);
/// The bar above the area (else below it, for an area at the screen's top).
static BAR_ABOVE: AtomicBool = AtomicBool::new(true);
static AREA: Mutex<Option<Region>> = Mutex::new(None);

/// The window's rectangle around `r`.
fn outer(r: Region, above: bool) -> RECT {
    if above {
        RECT { left: r.x - B, top: r.y - B - BAR, right: r.x + r.w + B, bottom: r.y + r.h + B }
    } else {
        RECT { left: r.x - B, top: r.y - B, right: r.x + r.w + B, bottom: r.y + r.h + B + BAR }
    }
}

/// The area inside a window at `w`.
fn inner(w: RECT, above: bool) -> Region {
    let top = if above { w.top + B + BAR } else { w.top + B };
    Region { x: w.left + B, y: top, w: w.right - w.left - 2 * B, h: w.bottom - w.top - 2 * B - BAR }
}

/// Make the window hollow: only the border and the bar are there (and take clicks).
unsafe fn shape(hwnd: HWND, r: Region, above: bool) {
    unsafe {
        let o = outer(r, above);
        let (w, h) = (o.right - o.left, o.bottom - o.top);
        let all = CreateRectRgn(0, 0, w, h);
        let hole_top = if above { B + BAR } else { B };
        let hole = CreateRectRgn(B, hole_top, B + r.w, hole_top + r.h);
        let frame = CreateRectRgn(0, 0, 0, 0);
        CombineRgn(frame, all, hole, RGN_DIFF);
        // The bar is whole even where it is wider than the border.
        let bar = if above { CreateRectRgn(0, 0, w, BAR + B) } else { CreateRectRgn(0, h - BAR - B, w, h) };
        CombineRgn(frame, frame, bar, RGN_OR);
        DeleteObject(all);
        DeleteObject(hole);
        DeleteObject(bar);
        // The system owns the region now.
        SetWindowRgn(hwnd, frame, 1);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // Everywhere it is (its border and bar) it is a caption: dragged, the window moves.
        WM_NCHITTEST => HTCAPTION as LRESULT,
        // Not maximized or folded away by a double click on the "caption".
        WM_NCLBUTTONDBLCLK => 0,
        WM_EXITSIZEMOVE => unsafe {
            let mut wr: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            let area = inner(wr, BAR_ABOVE.load(Ordering::Relaxed));
            if let Ok(mut a) = AREA.lock() {
                *a = Some(area);
            }
            MOVED.store(true, Ordering::Release);
            0
        },
        WM_PAINT => unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut all: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut all);
            // Red while recording, blue while not (Windows' colours are 0x00BBGGRR).
            let recording = RECORDING.load(Ordering::Relaxed);
            let ink = if recording { 0x0030_30E0 } else { 0x00D7_7800 };
            let brush = CreateSolidBrush(ink);
            FillRect(dc, &all, brush);
            DeleteObject(brush);
            let above = BAR_ABOVE.load(Ordering::Relaxed);
            let mut bar = all;
            if above {
                bar.bottom = bar.top + BAR;
            } else {
                bar.top = bar.bottom - BAR;
            }
            let text = if recording {
                "\u{25CF} Recording this area \u{2014} drag here to move it"
            } else {
                "Recording area \u{2014} drag here to move it"
            };
            let wide: Vec<u16> = text.encode_utf16().collect();
            let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let font = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, 0x00FF_FFFF);
            DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut bar, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
            0
        },
        WM_DESTROY => {
            // Only this window's: a new frame may be up already.
            let _ = HWND_AT.compare_exchange(hwnd as isize, 0, Ordering::AcqRel, Ordering::Relaxed);
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// The frame on screen; gone when dropped.
pub struct Frame;

impl Frame {
    /// Show the frame around `r` (an area of the virtual screen, physical pixels).
    pub fn show(r: Region) -> Frame {
        close();
        let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let above = r.y - B - BAR >= top;
        BAR_ABOVE.store(above, Ordering::Relaxed);
        MOVED.store(false, Ordering::Relaxed);
        if let Ok(mut a) = AREA.lock() {
            *a = Some(r);
        }
        std::thread::spawn(move || unsafe {
            let class: Vec<u16> = "MediaDownloaderRecordingFrame\0".encode_utf16().collect();
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_SIZEALL),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let o = outer(r, above);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                o.left,
                o.top,
                o.right - o.left,
                o.bottom - o.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            shape(hwnd, r, above);
            // Left out of screen captures (Windows 10 2004 and later; ignored before).
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(hwnd, 0x11);
            HWND_AT.store(hwnd as isize, Ordering::Release);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        Frame
    }

    /// Red with "Recording" while recording.
    pub fn set_recording(&self, on: bool) {
        if RECORDING.swap(on, Ordering::Relaxed) != on {
            let hwnd = HWND_AT.load(Ordering::Acquire) as HWND;
            if !hwnd.is_null() {
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 1) };
            }
        }
    }

    /// Where the area went, once each time it is dropped after a drag.
    pub fn take_moved(&self) -> Option<Region> {
        if MOVED.swap(false, Ordering::AcqRel) {
            AREA.lock().ok().and_then(|a| *a)
        } else {
            None
        }
    }

    /// Put the frame back around `r` (an area moved past the screen's edge, brought back).
    pub fn place(&self, r: Region) {
        if let Ok(mut a) = AREA.lock() {
            *a = Some(r);
        }
        let hwnd = HWND_AT.load(Ordering::Acquire) as HWND;
        if !hwnd.is_null() {
            let o = outer(r, BAR_ABOVE.load(Ordering::Relaxed));
            unsafe {
                SetWindowPos(hwnd, HWND_TOPMOST, o.left, o.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}

fn close() {
    let hwnd = HWND_AT.swap(0, Ordering::AcqRel) as HWND;
    if !hwnd.is_null() {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        RECORDING.store(false, Ordering::Relaxed);
        close();
    }
}
