//! Choosing what to record on the screen itself: the screen dims, a cross runs through the
//! pointer and a glass beside it shows each pixel; drag out an area, or click a window (or a
//! part of one) to take just that. Escape or a right click: none.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::capture::window_rect;
use super::layer::{self, Handler};
use super::paint::{self, Ink, Surface};
use super::screen::{self, Region};

/// A window on the desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub rect: Region,
}

/// The windows there are to record, the front one first; not the recorder's own.
pub fn windows() -> Vec<Win> {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        unsafe {
            let list = &mut *(l as *mut Vec<Win>);
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as _, 4);
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 || cloaked != 0 || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
                return 1;
            }
            let mut name = [0u16; 512];
            let n = GetWindowTextW(h, name.as_mut_ptr(), 512).max(0) as usize;
            let title = String::from_utf16_lossy(&name[..n]);
            if !title.is_empty()
                && title != "Program Manager"
                && let Some(rect) = window_rect(h as isize).filter(|r| r.w >= screen::LEAST && r.h >= screen::LEAST)
            {
                list.push(Win { hwnd: h as isize, title, rect });
            }
        }
        1
    }
    let mut list: Vec<Win> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut list as *mut _ as LPARAM) };
    list
}

/// The parts of a window large enough to record alone.
fn parts(h: isize) -> Vec<Region> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        unsafe {
            let list = &mut *(l as *mut Vec<Region>);
            let mut r: RECT = std::mem::zeroed();
            if IsWindowVisible(h) != 0 && GetWindowRect(h, &mut r) != 0 && r.right - r.left >= 120 && r.bottom - r.top >= 90 {
                list.push(Region { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top });
            }
        }
        1
    }
    let mut list: Vec<Region> = Vec::new();
    unsafe { EnumChildWindows(h as HWND, Some(each), &mut list as *mut _ as LPARAM) };
    list
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picked {
    Area(Region),
    Window(Win),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Area,
    Window,
}

/// The choice being made; dropped, it is off the screen.
pub struct Picker {
    rx: mpsc::Receiver<Option<Picked>>,
    _thread: layer::Thread,
}

impl Picker {
    pub fn start(want: Want, accent: Ink, wake: impl Fn() + 'static + Send) -> Picker {
        let (tx, rx) = mpsc::channel();
        let thread = layer::Thread::start("area picker", move || {
            let all = screen::desktop();
            let list = windows().into_iter().map(|w| (parts(w.hwnd), w)).collect();
            let Some(surface) = Surface::new(all.w, all.h) else { return layer::quit() };
            let at = screen::pointer();
            let p = Rc::new(RefCell::new(Pick { want, accent, all, list, surface, drawn: vec![all], from: None, at, done: false, tell: Box::new(move |r| {
                let _ = tx.send(r);
                wake();
            }) }));
            let h = layer::window(0, p.clone());
            paint::hide_from_capture(h);
            p.borrow_mut().draw(h);
            unsafe {
                ShowWindow(h, SW_SHOW);
                SetForegroundWindow(h);
                SetFocus(h);
            }
        });
        Picker { rx, _thread: thread }
    }

    /// The answer, once (`Some(None)`: called off).
    pub fn answer(&self) -> Option<Option<Picked>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

struct Pick {
    want: Want,
    accent: Ink,
    all: Region,
    list: Vec<(Vec<Region>, Win)>,
    surface: Surface,
    /// What isn't just dimmed, to be dimmed again.
    drawn: Vec<Region>,
    from: Option<(i32, i32)>,
    at: (i32, i32),
    done: bool,
    tell: Box<dyn Fn(Option<Picked>)>,
}

const DIM: Ink = Ink(0, 0, 0, 0.45);
/// All but clear, so that the click comes here.
const CLEAR: Ink = Ink(0, 0, 0, 0.005);

/// The area from one corner to the other, both pixels in it.
fn between(a: (i32, i32), b: (i32, i32)) -> Region {
    Region { x: a.0.min(b.0), y: a.1.min(b.1), w: (a.0 - b.0).abs() + 1, h: (a.1 - b.1).abs() + 1 }
}

/// The smallest part of the front window at a point (the window itself, when it has none).
fn under(list: &[(Vec<Region>, Win)], (x, y): (i32, i32)) -> Option<(Region, &Win)> {
    let (parts, w) = list.iter().find(|(_, w)| w.rect.contains(x, y))?;
    let best = parts.iter().filter(|r| r.contains(x, y)).min_by_key(|r| r.w as i64 * r.h as i64);
    Some((best.copied().unwrap_or(w.rect), w))
}

fn within(r: Region, b: Region) -> Region {
    let (x1, y1) = (r.x.max(b.x), r.y.max(b.y));
    Region { x: x1, y: y1, w: ((r.x + r.w).min(b.x + b.w) - x1).max(0), h: ((r.y + r.h).min(b.y + b.h) - y1).max(0) }
}

impl Pick {
    fn chosen(&self) -> Option<Region> {
        match self.from {
            Some(f) if self.dragged() => Some(between(f, self.at)),
            _ => under(&self.list, self.at).map(|(r, w)| within(if self.want == Want::Window { w.rect } else { r }, self.all)),
        }
    }

    /// A shaky click is still a click.
    fn dragged(&self) -> bool {
        self.want == Want::Area && self.from.is_some_and(|f| (f.0 - self.at.0).abs() > 4 || (f.1 - self.at.1).abs() > 4)
    }

    fn finish(&mut self, hwnd: HWND, r: Option<Picked>) {
        if !std::mem::replace(&mut self.done, true) {
            // Off the screen first: a recording may start right now.
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            (self.tell)(r);
            layer::quit();
        }
    }

    fn draw(&mut self, hwnd: HWND) {
        let all = self.all;
        let to = |r: Region| (r.x - all.x, r.y - all.y, r.w, r.h);
        let mut drawn = Vec::new();
        let chosen = self.chosen();
        let dragging = self.dragged();
        let zoom = paint::zoom_at(self.at.0, self.at.1);
        let accent = self.accent;
        let at = self.at;
        let mut b = self.surface.brush();
        for r in self.drawn.drain(..) {
            let (x, y, w, h) = to(r);
            b.set(x, y, w, h, DIM);
        }
        if let Some(r) = chosen {
            let (x, y, w, h) = to(r);
            let e = 2;
            b.set(x - e, y - e, w + 2 * e, h + 2 * e, accent);
            b.set(x, y, w, h, CLEAR);
            drawn.push(Region { x: r.x - e, y: r.y - e, w: w + 2 * e, h: h + 2 * e });
        }
        if self.want == Want::Area {
            for r in [Region { x: all.x, y: at.1, w: all.w, h: 1 }, Region { x: at.0, y: all.y, w: 1, h: all.h }] {
                let (x, y, w, h) = to(r);
                b.set(x, y, w, h, accent.alpha(0.9));
                drawn.push(r);
            }
        }
        // The glass, on the side with room, and what is chosen under it.
        let px = |v: f32| (v * zoom).round() as i32;
        let (glass, pill) = (px(126.0), px(26.0));
        let words = match chosen {
            Some(r) if dragging => format!("{} × {}", r.w, r.h),
            Some(r) => format!("{} × {}   Click to take this", r.w, r.h),
            None => format!("{}, {}", at.0, at.1),
        };
        let t = paint::text(&words, px(13.0), true);
        let gap = px(18.0);
        let show_glass = self.want == Want::Area;
        let (bw, bh) = (if show_glass { glass.max(t.w + px(20.0)) } else { t.w + px(20.0) }, if show_glass { glass + px(6.0) + pill } else { pill });
        let m = screen::screen_at(&screen::monitors(), at.0, at.1).map_or(all, |m| m.rect());
        let bx = if at.0 + gap + bw < m.x + m.w { at.0 + gap } else { at.0 - gap - bw };
        let by = if at.1 + gap + bh < m.y + m.h { at.1 + gap } else { at.1 - gap - bh };
        let (x, y) = (bx - all.x, by - all.y);
        let mut py = y;
        if show_glass {
            let gx = x + (bw - glass) / 2;
            magnify(&mut b, at, gx, y, glass, accent);
            py += glass + px(6.0);
        }
        let pw = t.w + px(20.0);
        let pill_x = x + (bw - pw) / 2;
        b.round(pill_x as f32, py as f32, pw as f32, pill as f32, pill as f32 / 2.0, Ink(18, 18, 20, 0.92));
        b.text(&t, pill_x + px(10.0), py + (pill - t.h) / 2, Ink::WHITE);
        drawn.push(Region { x: bx - 2, y: by - 2, w: bw + 4, h: bh + 4 });
        self.drawn = drawn;
        self.surface.show(hwnd, all.x, all.y, 1.0);
    }
}

/// The pixels around the pointer, nine times as large, in a round glass.
fn magnify(b: &mut paint::Brush<'_, [u8]>, at: (i32, i32), x: i32, y: i32, size: i32, accent: Ink) {
    const SEEN: i32 = 15;
    let mut px = [0u8; (SEEN * SEEN * 4) as usize];
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, SEEN, SEEN);
        let old = SelectObject(dc, bmp);
        BitBlt(dc, 0, 0, SEEN, SEEN, screen, at.0 - SEEN / 2, at.1 - SEEN / 2, SRCCOPY);
        SelectObject(dc, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: SEEN, biHeight: -SEEN, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        GetDIBits(dc, bmp, 0, SEEN as u32, px.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    let r = size as f32 / 2.0;
    let line = b.w as usize * 4;
    for dy in 0..size {
        for dx in 0..size {
            let (fx, fy) = (dx as f32 + 0.5 - r, dy as f32 + 0.5 - r);
            if fx * fx + fy * fy > (r - 1.0) * (r - 1.0) || x + dx < 0 || y + dy < 0 || x + dx >= b.w || y + dy >= b.h {
                continue;
            }
            let from = ((dy * SEEN / size) * SEEN + dx * SEEN / size) as usize * 4;
            let to = (y + dy) as usize * line + (x + dx) as usize * 4;
            b.px[to..to + 3].copy_from_slice(&px[from..from + 3]);
            b.px[to + 3] = 255;
        }
    }
    let one = size as f32 / SEEN as f32;
    let mid = (SEEN / 2) as f32 * one;
    b.round_edge(x as f32 + mid - 1.0, y as f32 + mid - 1.0, one + 2.0, one + 2.0, 0.0, 1.5, accent);
    b.ellipse(x as f32 + 1.0, y as f32 + 1.0, size as f32 - 2.0, size as f32 - 2.0, 2.0, Ink::WHITE);
}

impl Handler for Pick {
    fn on(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let at = || {
            let (x, y) = layer::point(l);
            (x + self.all.x, y + self.all.y)
        };
        match msg {
            WM_SETCURSOR => layer::cursor(if self.want == Want::Area { IDC_CROSS } else { IDC_HAND }),
            WM_MOUSEMOVE if !self.done => {
                let p = at();
                if p != self.at {
                    self.at = p;
                    self.draw(hwnd);
                }
            }
            WM_LBUTTONDOWN => {
                self.at = at();
                self.from = Some(self.at);
                unsafe { SetCapture(hwnd) };
            }
            WM_LBUTTONUP if self.from.is_some() => {
                self.at = at();
                unsafe { ReleaseCapture() };
                let got = if self.dragged() || self.want == Want::Area {
                    self.chosen().map(|r| Picked::Area(screen::normalize(r, self.all)))
                } else {
                    under(&self.list, self.at).map(|(_, w)| Picked::Window(w.clone()))
                };
                match got {
                    Some(g) => self.finish(hwnd, Some(g)),
                    None => self.from = None,
                }
            }
            WM_RBUTTONUP => self.finish(hwnd, None),
            WM_KEYDOWN if w == VK_ESCAPE as usize => self.finish(hwnd, None),
            // The arrows move the pointer by a pixel.
            WM_KEYDOWN => {
                let (dx, dy) = match w as u16 {
                    VK_LEFT => (-1, 0),
                    VK_RIGHT => (1, 0),
                    VK_UP => (0, -1),
                    VK_DOWN => (0, 1),
                    _ => return None,
                };
                let (x, y) = screen::pointer();
                unsafe { SetCursorPos(x + dx, y + dy) };
            }
            // Another program came in front (Alt+Tab, a Windows prompt).
            WM_ACTIVATE if w & 0xFFFF == 0 => self.finish(hwnd, None),
            WM_CLOSE => self.finish(hwnd, None),
            _ => return None,
        }
        Some(if msg == WM_SETCURSOR { 1 } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_takes_the_smallest_part_of_the_front_window() {
        let r = |x, y, w, h| Region { x, y, w, h };
        let win = |hwnd, rect| Win { hwnd, title: "w".into(), rect };
        let list = vec![(vec![r(10, 40, 200, 100), r(20, 50, 130, 95)], win(1, r(0, 0, 300, 200))), (vec![], win(2, r(0, 0, 1000, 800)))];
        assert_eq!(under(&list, (30, 60)).unwrap().0, r(20, 50, 130, 95));
        assert_eq!(under(&list, (5, 5)).unwrap().0, r(0, 0, 300, 200));
        assert_eq!(under(&list, (500, 500)).map(|(r, w)| (r.w, w.hwnd)), Some((1000, 2)));
        assert!(under(&list, (1500, 5)).is_none());
        // Both corners' pixels are in the area, whichever way it is dragged.
        assert_eq!(between((10, 10), (0, 5)), r(0, 5, 11, 6));
    }
}
