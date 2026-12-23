//! Drawing for the recorder's own windows on the screen (the area picker, the frame and its bar,
//! the drawing layer): smooth shapes, the app's icons and Windows' text, on see-through windows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Rect, Stroke, Transform};
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

use super::compose::Canvas;
use crate::icons::Icon;

/// Red, green, blue, and how solid (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink(pub u8, pub u8, pub u8, pub f32);

impl Ink {
    pub const WHITE: Ink = Ink(255, 255, 255, 1.0);
    pub fn alpha(self, a: f32) -> Ink {
        Ink(self.0, self.1, self.2, self.3 * a)
    }
    pub fn of(c: egui::Color32) -> Ink {
        Ink(c.r(), c.g(), c.b(), 1.0)
    }
    /// The windows' pixels are blue first; tiny-skia's red first: swapped here once.
    fn paint(self) -> Paint<'static> {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.set_color(Color::from_rgba8(self.2, self.1, self.0, (self.3.clamp(0.0, 1.0) * 255.0).round() as u8));
        p
    }
}

// ---- Text ------------------------------------------------------------------------------------

/// How much of each pixel a text covers.
pub struct Text {
    pub w: i32,
    pub h: i32,
    cover: Vec<u8>,
}

/// `s` in Segoe UI, `size` pixels high (any script Windows has).
pub fn text(s: &str, size: i32, bold: bool) -> Rc<Text> {
    type Made = HashMap<(String, i32, bool), Rc<Text>>;
    thread_local!(static MADE: RefCell<Made> = RefCell::default());
    MADE.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 300 {
            m.clear();
        }
        m.entry((s.to_owned(), size, bold)).or_insert_with(|| Rc::new(set(s, size, bold))).clone()
    })
}

/// Set four times as large and brought down: smooth, and spaced as designed (GDI bends small
/// letters to whole pixels).
fn set(s: &str, size: i32, bold: bool) -> Text {
    if size > 60 {
        return rough(s, size, bold);
    }
    const K: i32 = 4;
    let big = rough(s, size * K, bold);
    let (w, h) = ((big.w + K - 1) / K, (big.h + K - 1) / K);
    let mut cover = vec![0; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0;
            for j in y * K..((y + 1) * K).min(big.h) {
                for i in x * K..((x + 1) * K).min(big.w) {
                    sum += big.cover.get((j * big.w + i) as usize).copied().unwrap_or(0) as i32;
                }
            }
            cover[(y * w + x) as usize] = (sum / (K * K)) as u8;
        }
    }
    Text { w, h, cover }
}

fn rough(s: &str, size: i32, bold: bool) -> Text {
    let wide: Vec<u16> = s.encode_utf16().collect();
    if wide.is_empty() {
        return Text { w: 0, h: size, cover: Vec::new() };
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(std::ptr::null_mut(), screen);
        let face = crate::win::wide("Segoe UI");
        let font = CreateFontW(-size, 0, 0, 0, if bold { 600 } else { 400 }, 0, 0, 0, 1, 0, 0, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
        let old = SelectObject(dc, font);
        let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
        DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut r, DT_CALCRECT | DT_NOPREFIX);
        let (w, h) = ((r.right + 2).clamp(1, 8000), r.bottom.clamp(1, 4000));
        let mut out = Text { w, h, cover: vec![0; (w * h) as usize] };
        if let Some((bmp, bits)) = dib(dc, w, h) {
            let old = SelectObject(dc, bmp);
            std::ptr::write_bytes(bits, 0, (w * h * 4) as usize);
            SetTextColor(dc, 0x00FF_FFFF);
            SetBkMode(dc, TRANSPARENT as _);
            r.right = w;
            DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut r, DT_NOPREFIX);
            GdiFlush();
            for (i, c) in out.cover.iter_mut().enumerate() {
                *c = *bits.add(i * 4 + 1);
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        SelectObject(dc, old);
        DeleteObject(font);
        DeleteDC(dc);
        out
    }
}

unsafe fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits = std::ptr::null_mut();
        let b = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        (!b.is_null() && !bits.is_null()).then_some((b, bits as *mut u8))
    }
}

/// White text with a soft dark edge, to be laid over a picture.
pub fn label(s: &str, size: i32) -> Canvas {
    let t = text(s, size, true);
    let edge = (size / 14).max(1);
    let (w, h) = (t.w + edge * 2, t.h + edge * 2);
    let mut b = Brush { w, h, px: &mut vec![0; (w * h * 4) as usize] };
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
        b.text(&t, edge + dx * edge, edge + dy * edge, Ink(0, 0, 0, 0.5));
    }
    b.text(&t, edge, edge, Ink::WHITE);
    Canvas { w: w as usize, h: h as usize, px: std::mem::take(b.px) }
}

// ---- Shapes ----------------------------------------------------------------------------------

/// Draws on pixels in BGRA with premultiplied alpha.
pub struct Brush<'a, P: AsMut<[u8]> + ?Sized = Vec<u8>> {
    pub w: i32,
    pub h: i32,
    pub px: &'a mut P,
}

impl<P: AsMut<[u8]> + ?Sized> Brush<'_, P> {
    fn map(&mut self) -> PixmapMut<'_> {
        PixmapMut::from_bytes(self.px.as_mut(), self.w as u32, self.h as u32).expect("the brush's size")
    }

    /// Everything clear.
    pub fn wipe(&mut self) {
        self.px.as_mut().fill(0);
    }

    /// A rectangle's pixels set, not blended: also back to clear.
    pub fn set(&mut self, x: i32, y: i32, w: i32, h: i32, ink: Ink) {
        let (x1, x2) = (x.clamp(0, self.w), (x + w).clamp(0, self.w));
        let q = |v: u8| (v as f32 * ink.3).round() as u8;
        let p = [q(ink.2), q(ink.1), q(ink.0), (ink.3 * 255.0).round() as u8];
        let line = self.w as usize * 4;
        for y in y.clamp(0, self.h)..(y + h).clamp(0, self.h) {
            let row = &mut self.px.as_mut()[y as usize * line..][x1 as usize * 4..x2.max(x1) as usize * 4];
            row.chunks_exact_mut(4).for_each(|t| t.copy_from_slice(&p));
        }
    }

    pub fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, ink: Ink) {
        if let Some(p) = rounded(x, y, w, h, r) {
            self.map().fill_path(&p, &ink.paint(), FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn round_edge(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, ink: Ink) {
        if let Some(p) = rounded(x + width / 2.0, y + width / 2.0, w - width, h - width, (r - width / 2.0).max(0.0)) {
            self.map().stroke_path(&p, &ink.paint(), &Stroke { width, ..Default::default() }, Transform::identity(), None);
        }
    }

    pub fn dot(&mut self, x: f32, y: f32, r: f32, ink: Ink) {
        if let Some(p) = PathBuilder::from_circle(x, y, r) {
            self.map().fill_path(&p, &ink.paint(), FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn ellipse(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, ink: Ink) {
        if let Some(p) = Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)).and_then(PathBuilder::from_oval) {
            self.map().stroke_path(&p, &ink.paint(), &Stroke { width, ..Default::default() }, Transform::identity(), None);
        }
    }

    /// A line through all the points, smoothed when `smooth`.
    pub fn line(&mut self, at: &[(f32, f32)], width: f32, ink: Ink, smooth: bool) {
        let Some(&(x, y)) = at.first() else { return };
        if at.iter().all(|p| *p == (x, y)) {
            return self.dot(x, y, width / 2.0, ink);
        }
        let mut b = PathBuilder::new();
        b.move_to(x, y);
        if smooth && at.len() > 2 {
            for w in at[1..].windows(2) {
                b.quad_to(w[0].0, w[0].1, (w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
            }
            let l = at[at.len() - 1];
            b.line_to(l.0, l.1);
        } else {
            at[1..].iter().for_each(|p| b.line_to(p.0, p.1));
        }
        if let Some(p) = b.finish() {
            let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.map().stroke_path(&p, &ink.paint(), &s, Transform::identity(), None);
        }
    }

    pub fn arrow(&mut self, a: (f32, f32), b: (f32, f32), width: f32, ink: Ink) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = (dx * dx + dy * dy).sqrt().max(0.001);
        let (ux, uy) = (dx / long, dy / long);
        let head = (width * 4.0).max(12.0).min(long);
        let neck = (b.0 - ux * head * 0.8, b.1 - uy * head * 0.8);
        self.line(&[a, neck], width, ink, false);
        let mut p = PathBuilder::new();
        p.move_to(b.0, b.1);
        let back = (b.0 - ux * head, b.1 - uy * head);
        p.line_to(back.0 - uy * head * 0.5, back.1 + ux * head * 0.5);
        p.line_to(back.0 + uy * head * 0.5, back.1 - ux * head * 0.5);
        p.close();
        if let Some(p) = p.finish() {
            self.map().fill_path(&p, &ink.paint(), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// Rub out along a line.
    pub fn rub(&mut self, at: &[(f32, f32)], width: f32) {
        let mut b = PathBuilder::new();
        let Some(&(x, y)) = at.first() else { return };
        b.move_to(x, y);
        b.line_to(x + 0.01, y);
        at[1..].iter().for_each(|p| b.line_to(p.0, p.1));
        if let Some(p) = b.finish() {
            let mut paint = Ink::WHITE.paint();
            paint.blend_mode = tiny_skia::BlendMode::Clear;
            let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.map().stroke_path(&p, &paint, &s, Transform::identity(), None);
        }
    }

    pub fn icon(&mut self, i: Icon, x: f32, y: f32, size: f32, ink: Ink) {
        type Made = HashMap<(Icon, u32, [u8; 3]), Rc<tiny_skia::Pixmap>>;
        thread_local!(static MADE: RefCell<Made> = RefCell::default());
        let px = size.round().max(1.0) as u32;
        let pic = MADE.with(|m| {
            m.borrow_mut()
                .entry((i, px, [ink.0, ink.1, ink.2]))
                .or_insert_with(|| {
                    let mut p = tiny_skia::Pixmap::new(px, px).unwrap();
                    // Blue and red swapped, as everywhere here.
                    let svg = i.drawn(&format!("#{:02x}{:02x}{:02x}", ink.2, ink.1, ink.0));
                    if let Ok(t) = resvg::usvg::Tree::from_str(&svg, &Default::default()) {
                        let k = px as f32 / t.size().width();
                        resvg::render(&t, Transform::from_scale(k, k), &mut p.as_mut());
                    }
                    Rc::new(p)
                })
                .clone()
        });
        let paint = tiny_skia::PixmapPaint { opacity: ink.3, ..Default::default() };
        self.map().draw_pixmap(x.round() as i32, y.round() as i32, (*pic).as_ref(), &paint, Transform::identity(), None);
    }

    pub fn text(&mut self, t: &Text, x: i32, y: i32, ink: Ink) {
        let (w, h) = (self.w, self.h);
        let px = self.px.as_mut();
        for ty in (-y).max(0)..t.h.min(h - y) {
            for tx in (-x).max(0)..t.w.min(w - x) {
                let a = t.cover[(ty * t.w + tx) as usize] as f32 / 255.0 * ink.3;
                if a <= 0.0 {
                    continue;
                }
                let p = &mut px[((ty + y) * w + tx + x) as usize * 4..][..4];
                for (p, c) in p.iter_mut().zip([ink.2, ink.1, ink.0, 255]) {
                    *p = (c as f32 * a + *p as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
    }

    /// Text in the middle of a rectangle's height, at its left, middle or right (0, 0.5, 1).
    pub fn text_in(&mut self, s: &str, (x, y, w, h): (f32, f32, f32, f32), across: f32, size: i32, bold: bool, ink: Ink) {
        let t = text(s, size, bold);
        self.text(&t, (x + (w - t.w as f32) * across).round() as i32, (y + (h - t.h as f32) / 2.0).round() as i32, ink);
    }
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    let k = r * 0.5523;
    let (x2, y2) = (x + w, y + h);
    let mut b = PathBuilder::new();
    b.move_to(x + r, y);
    b.line_to(x2 - r, y);
    b.cubic_to(x2 - r + k, y, x2, y + r - k, x2, y + r);
    b.line_to(x2, y2 - r);
    b.cubic_to(x2, y2 - r + k, x2 - r + k, y2, x2 - r, y2);
    b.line_to(x + r, y2);
    b.cubic_to(x + r - k, y2, x, y2 - r + k, x, y2 - r);
    b.line_to(x, y + r);
    b.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    b.close();
    b.finish()
}

// ---- See-through windows ---------------------------------------------------------------------

/// The pixels of a layered window.
pub struct Surface {
    pub w: i32,
    pub h: i32,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl Surface {
    pub fn new(w: i32, h: i32) -> Option<Surface> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let Some((bmp, bits)) = dib(dc, w, h) else {
                DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp);
            Some(Surface { w, h, dc, bmp, old, bits })
        }
    }

    pub fn brush(&mut self) -> Brush<'_, [u8]> {
        Brush { w: self.w, h: self.h, px: unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize) } }
    }

    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) }
    }

    /// Show it as window `hwnd` at (`x`, `y`) of the desktop, `alpha` over all.
    pub fn show(&self, hwnd: HWND, x: i32, y: i32, alpha: f32) {
        unsafe {
            GdiFlush();
            let (at, size, from) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 });
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(hwnd, std::ptr::null_mut(), &at, &size, self.dc, &from, 0, &blend, ULW_ALPHA);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// How much larger than at 96 dpi things are on the screen at (`x`, `y`).
pub fn zoom_at(x: i32, y: i32) -> f32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut a, mut b) = (96, 96);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut a, &mut b);
        (a as f32 / 96.0).clamp(1.0, 4.0)
    }
}

/// Leave a window out of recordings and screenshots: whether Windows does (10, version 2004 and
/// later).
pub fn hide_from_capture(hwnd: HWND) -> bool {
    // To look at them in a picture while working on them.
    if cfg!(debug_assertions) && std::env::var_os("MD_SHOW").is_some() {
        return false;
    }
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(hwnd, 0x11) != 0 }
}

/// One of the app's ordinary windows, by its title: left out of what is captured, or not.
pub fn keep_out(title: &str, out: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let t = crate::win::wide(title);
    unsafe {
        let mut h = std::ptr::null_mut();
        loop {
            h = FindWindowExW(std::ptr::null_mut(), h, std::ptr::null(), t.as_ptr());
            if h.is_null() {
                return;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == std::process::id() {
                if out {
                    hide_from_capture(h);
                } else {
                    SetWindowDisplayAffinity(h, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(w: i32, h: i32, f: impl FnOnce(&mut Brush)) -> Vec<u8> {
        let mut px = vec![0; (w * h * 4) as usize];
        f(&mut Brush { w, h, px: &mut px });
        px
    }

    #[test]
    fn colours_come_out_as_asked() {
        let px = canvas(20, 20, |b| {
            b.round(0.0, 0.0, 20.0, 20.0, 0.0, Ink(250, 10, 60, 1.0));
        });
        assert_eq!(&px[..4], [60, 10, 250, 255]);
        let px = canvas(40, 40, |b| b.icon(Icon::StopAll, 0.0, 0.0, 40.0, Ink(255, 0, 0, 1.0)));
        assert!(px.chunks_exact(4).any(|p| p == [0, 0, 255, 255]), "the icon is red");
        assert!(px.chunks_exact(4).all(|p| p[0] == 0));
    }

    #[test]
    fn text_in_any_script_covers_something_and_drawing_past_the_edge_is_safe() {
        for s in ["REC", "রেকর্ড", "録画 🎥"] {
            assert!(text(s, 20, false).cover.iter().any(|c| *c > 200), "{s}");
        }
        canvas(10, 10, |b| {
            b.text(&text("long enough", 20, true), -15, -3, Ink::WHITE);
            b.text(&text("", 20, true), 0, 0, Ink::WHITE);
            b.set(-5, -5, 100, 100, Ink::WHITE);
            b.arrow((3.0, 3.0), (3.0, 3.0), 4.0, Ink::WHITE);
            b.line(&[(1.0, 1.0)], 3.0, Ink::WHITE, true);
        });
        assert!(label("আমার চ্যানেল", 30).px.chunks_exact(4).any(|p| p == [255, 255, 255, 255]));
    }
}
