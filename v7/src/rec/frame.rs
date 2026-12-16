//! The recording area's frame (the screen recorder's "Select area..."): a border just outside the
//! chosen area and a bar on its edge, always on top, so it is plain what is recorded. Drag the
//! bar or the border to move the area, also while recording; the frame itself is never in the
//! recording (it lies outside the area, and Windows leaves it out of screen captures). Its own
//! thread and message loop, in physical pixels.
//!
//! The bar is also a toolbar: before recording ● REC, the area's size and ✕ (forget the area);
//! while recording the time, Pause/Resume, Stop and the system sound's and microphone's levels.
//! Its buttons' clicks come to the screen recorder through [`Frame::take_command`].

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CombineRgn, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateRectRgn,
    CreateSolidBrush, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, HDC, InvalidateRect, PAINTSTRUCT, RGN_DIFF, RGN_OR, SRCCOPY, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::screen::Region;

/// The border's width and the bar's height, in pixels.
const B: i32 = 4;
const BAR: i32 = 30;
/// The bar is at least this wide (wider than a small area), so its buttons fit.
const MIN_BAR: i32 = 470;

/// A button of the bar, clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Record,
    Pause,
    Resume,
    Stop,
    Forget,
}

impl Command {
    fn from_u8(v: u8) -> Option<Command> {
        [Command::Record, Command::Pause, Command::Resume, Command::Stop, Command::Forget].get(v.checked_sub(1)? as usize).copied()
    }
    fn to_u8(self) -> u8 {
        self as u8 + 1
    }
}

/// What the bar shows: 0 not recording, 1 recording, 2 paused.
static STATE: AtomicU8 = AtomicU8::new(0);
static SECONDS: AtomicU32 = AtomicU32::new(0);
/// The system sound's and the microphone's levels, 0..1000 each (high and low half).
static LEVELS: AtomicU32 = AtomicU32::new(0);
/// The last button clicked, not yet taken (0: none).
static COMMAND: AtomicU8 = AtomicU8::new(0);
/// The button the mouse went down on.
static PRESSED: AtomicU8 = AtomicU8::new(0);

/// One frame at a time (the screen recorder has one area).
static HWND_AT: AtomicIsize = AtomicIsize::new(0);
static RECORDING: AtomicBool = AtomicBool::new(false);
static MOVED: AtomicBool = AtomicBool::new(false);
/// The bar above the area (else below it, for an area at the screen's top).
static BAR_ABOVE: AtomicBool = AtomicBool::new(true);
static AREA: Mutex<Option<Region>> = Mutex::new(None);

/// The window's rectangle around `r` (the bar may reach past the area's right side).
fn outer(r: Region, above: bool) -> RECT {
    let right = r.x - B + (r.w + 2 * B).max(MIN_BAR);
    if above {
        RECT { left: r.x - B, top: r.y - B - BAR, right, bottom: r.y + r.h + B }
    } else {
        RECT { left: r.x - B, top: r.y - B, right, bottom: r.y + r.h + B + BAR }
    }
}

/// The area inside a window at `w` (its size is the area's own).
fn inner(w: RECT, above: bool, size: Region) -> Region {
    let top = if above { w.top + B + BAR } else { w.top + B };
    Region { x: w.left + B, y: top, w: size.w, h: size.h }
}

/// Make the window hollow: only the border and the bar are there (and take clicks).
unsafe fn shape(hwnd: HWND, r: Region, above: bool) {
    unsafe {
        let o = outer(r, above);
        let (w, h) = (o.right - o.left, o.bottom - o.top);
        let all = CreateRectRgn(0, 0, r.w + 2 * B, h);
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

/// The bar's rectangle in the window.
unsafe fn bar_rect(hwnd: HWND) -> RECT {
    let mut all: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut all) };
    let mut bar = all;
    if BAR_ABOVE.load(Ordering::Relaxed) {
        bar.bottom = bar.top + BAR;
    } else {
        bar.top = bar.bottom - BAR;
    }
    bar
}

/// The bar's buttons now (by what it shows) and where they are.
fn buttons(bar: RECT) -> Vec<(Command, RECT, &'static str)> {
    let (top, bottom) = (bar.top + 3, bar.bottom - 3);
    let at = |x: i32, w: i32| RECT { left: bar.left + x, top, right: bar.left + x + w, bottom };
    match STATE.load(Ordering::Relaxed) {
        0 => vec![
            (Command::Record, at(6, 74), "\u{25CF} REC"),
            (Command::Forget, RECT { left: bar.right - 34, top, right: bar.right - 6, bottom }, "\u{2715}"),
        ],
        state => vec![
            if state == 1 { (Command::Pause, at(100, 82), "\u{275A}\u{275A} Pause") } else { (Command::Resume, at(100, 82), "\u{25B6} Resume") },
            (Command::Stop, at(188, 70), "\u{25A0} Stop"),
        ],
    }
}

fn hit(bar: RECT, p: POINT) -> Option<Command> {
    buttons(bar)
        .into_iter()
        .find(|(_, r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
        .map(|(c, _, _)| c)
}

unsafe fn text(dc: HDC, s: &str, mut r: RECT, flags: u32) {
    let wide: Vec<u16> = s.encode_utf16().collect();
    unsafe { DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut r, flags | DT_VCENTER | DT_SINGLELINE) };
}

unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    unsafe {
        let b = CreateSolidBrush(color);
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
}

/// A small level meter: a dark trough, green (then yellow, red near the top).
unsafe fn meter(dc: HDC, r: RECT, level: f32) {
    unsafe {
        fill(dc, r, 0x0020_2020);
        let w = ((r.right - r.left - 2) as f32 * level.clamp(0.0, 1.0)) as i32;
        if w > 0 {
            let color = if level > 0.9 { 0x0030_30FF } else if level > 0.6 { 0x0000_D0FF } else { 0x0040_C040 };
            fill(dc, RECT { left: r.left + 1, top: r.top + 1, right: r.left + 1 + w, bottom: r.bottom - 1 }, color);
        }
    }
}

/// Draw the frame and its bar (into a bitmap first: no flicker as the time and meters change).
unsafe fn paint(hwnd: HWND, dc: HDC) {
    unsafe {
        let mut all: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut all);
        let (w, h) = (all.right, all.bottom);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let old_bmp = SelectObject(mem, bmp);
        let state = STATE.load(Ordering::Relaxed);
        // Red while recording, amber while paused, blue while not (0x00BBGGRR).
        let ink = match state {
            1 => 0x0030_30E0,
            2 => 0x0000_8CE0,
            _ => 0x00D7_7800,
        };
        let dark = match state {
            1 => 0x0020_20A8,
            2 => 0x0000_60A8,
            _ => 0x00A0_5800,
        };
        fill(mem, all, ink);
        let bar = bar_rect(hwnd);
        let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
        let font = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let old_font = SelectObject(mem, font);
        SetBkMode(mem, TRANSPARENT as _);
        SetTextColor(mem, 0x00FF_FFFF);
        let pressed = Command::from_u8(PRESSED.load(Ordering::Relaxed));
        for (c, r, label) in buttons(bar) {
            fill(mem, r, if pressed == Some(c) { 0x0010_1010 } else { dark });
            text(mem, label, r, DT_CENTER);
        }
        let area = AREA.lock().ok().and_then(|a| *a);
        if state == 0 {
            let size = area.map(|a| format!("{} \u{00D7} {}", a.w, a.h)).unwrap_or_default();
            text(mem, &size, RECT { left: bar.left + 90, right: bar.left + 200, ..bar }, DT_LEFT);
            text(mem, "drag here to move", RECT { left: bar.left + 200, right: bar.right - 40, ..bar }, DT_CENTER);
        } else {
            let secs = SECONDS.load(Ordering::Relaxed);
            let time = format!("{} {:02}:{:02}:{:02}", if state == 1 { "\u{25CF}" } else { "\u{275A}\u{275A}" }, secs / 3600, secs / 60 % 60, secs % 60);
            text(mem, &time, RECT { left: bar.left + 8, right: bar.left + 98, ..bar }, DT_LEFT);
            let lv = LEVELS.load(Ordering::Relaxed);
            let (sys, mic) = ((lv >> 16) as f32 / 1000.0, (lv & 0xFFFF) as f32 / 1000.0);
            let mut x = bar.left + 268;
            for (name, level) in [("Mic", mic), ("Sys", sys)] {
                text(mem, name, RECT { left: x, right: x + 30, ..bar }, DT_LEFT);
                meter(mem, RECT { left: x + 30, top: bar.top + 10, right: x + 90, bottom: bar.bottom - 10 }, level);
                x += 100;
            }
        }
        SelectObject(mem, old_font);
        DeleteObject(font);
        BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        DeleteObject(bmp);
        DeleteDC(mem);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // Its buttons are buttons; everywhere else (border, bar) it is a caption: dragged, the
        // window moves.
        WM_NCHITTEST => unsafe {
            let mut p = POINT { x: (l & 0xFFFF) as i16 as i32, y: ((l >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(hwnd, &mut p);
            if hit(bar_rect(hwnd), p).is_some() { HTCLIENT as LRESULT } else { HTCAPTION as LRESULT }
        },
        WM_SETCURSOR if (l & 0xFFFF) as u32 == HTCLIENT => unsafe {
            SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
            1
        },
        WM_LBUTTONDOWN => unsafe {
            let p = POINT { x: (l & 0xFFFF) as i16 as i32, y: ((l >> 16) & 0xFFFF) as i16 as i32 };
            PRESSED.store(hit(bar_rect(hwnd), p).map_or(0, Command::to_u8), Ordering::Relaxed);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        },
        WM_LBUTTONUP => unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            let p = POINT { x: (l & 0xFFFF) as i16 as i32, y: ((l >> 16) & 0xFFFF) as i16 as i32 };
            let down = PRESSED.swap(0, Ordering::Relaxed);
            if let Some(c) = hit(bar_rect(hwnd), p).filter(|c| c.to_u8() == down) {
                COMMAND.store(c.to_u8(), Ordering::Release);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        },
        WM_ERASEBKGND => 1,
        // Not maximized or folded away by a double click on the "caption".
        WM_NCLBUTTONDBLCLK => 0,
        WM_EXITSIZEMOVE => unsafe {
            let mut wr: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            if let Ok(mut a) = AREA.lock() {
                if let Some(size) = *a {
                    *a = Some(inner(wr, BAR_ABOVE.load(Ordering::Relaxed), size));
                }
            }
            MOVED.store(true, Ordering::Release);
            0
        },
        WM_PAINT => unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, dc);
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
        COMMAND.store(0, Ordering::Relaxed);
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

    /// What the bar shows: not recording (`None`), recording or paused (`Some(paused)`), the
    /// time recorded and the levels (system, microphone). Redrawn when it changed.
    pub fn set_status(&self, recording: Option<bool>, seconds: u32, levels: (f32, f32)) {
        let state = match recording {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        RECORDING.store(state != 0, Ordering::Relaxed);
        let q = |v: f32| (v.clamp(0.0, 1.0) * 1000.0) as u32;
        let lv = if state == 0 { 0 } else { q(levels.0) << 16 | q(levels.1) };
        let changed = (STATE.swap(state, Ordering::Relaxed) != state)
            | (SECONDS.swap(seconds, Ordering::Relaxed) != seconds)
            | (LEVELS.swap(lv, Ordering::Relaxed) != lv);
        if changed {
            let hwnd = HWND_AT.load(Ordering::Acquire) as HWND;
            if !hwnd.is_null() {
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            }
        }
    }

    /// A button of the bar that was clicked, once.
    pub fn take_command(&self) -> Option<Command> {
        Command::from_u8(COMMAND.swap(0, Ordering::AcqRel))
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
        STATE.store(0, Ordering::Relaxed);
        COMMAND.store(0, Ordering::Relaxed);
        close();
    }
}
