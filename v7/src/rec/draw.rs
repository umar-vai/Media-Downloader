//! Drawing on the screen, while recording or not: a pen, a highlighter, lines, arrows, boxes,
//! ellipses, numbers and text, on a clear sheet over everything. The sheet is recorded; its
//! palette is not.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::layer::{self, Handler};
use super::paint::{self, Brush, Ink, Surface};
use super::screen::{self, Region};
use crate::icons::Icon;
use crate::ui::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    /// The mouse works the programs under the sheet.
    Pointer,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Box,
    Ellipse,
    Number,
    Text,
    Eraser,
}

const TOOLS: [(Tool, Icon, &str); 10] = [
    (Tool::Pointer, Icon::Pointer, "Use the mouse"),
    (Tool::Pen, Icon::Pencil, "Pen"),
    (Tool::Highlighter, Icon::Highlighter, "Highlighter"),
    (Tool::Line, Icon::Line, "Line"),
    (Tool::Arrow, Icon::Arrow, "Arrow"),
    (Tool::Box, Icon::Box, "Box"),
    (Tool::Ellipse, Icon::Ellipse, "Ellipse"),
    (Tool::Number, Icon::Number, "Numbers"),
    (Tool::Text, Icon::Letters, "Text"),
    (Tool::Eraser, Icon::Eraser, "Eraser"),
];
const COLORS: [Ink; 8] = [
    Ink(230, 45, 45, 1.0),
    Ink(245, 140, 20, 1.0),
    Ink(250, 210, 30, 1.0),
    Ink(40, 175, 80, 1.0),
    Ink(30, 130, 240, 1.0),
    Ink(150, 80, 220, 1.0),
    Ink(20, 20, 20, 1.0),
    Ink(255, 255, 255, 1.0),
];
const WIDTHS: [f32; 3] = [3.0, 6.0, 12.0];

#[derive(Clone, Debug, PartialEq)]
struct Mark {
    tool: Tool,
    at: Vec<(f32, f32)>,
    ink: Ink,
    width: f32,
    text: String,
}

impl Mark {
    fn paint(&self, b: &mut Brush<'_, [u8]>) {
        let (a, z) = (self.at[0], self.at[self.at.len() - 1]);
        let (x, y, w, h) = (a.0.min(z.0), a.1.min(z.1), (a.0 - z.0).abs(), (a.1 - z.1).abs());
        match self.tool {
            Tool::Pointer => {}
            Tool::Pen => b.line(&self.at, self.width, self.ink, true),
            Tool::Highlighter => b.line(&self.at, self.width * 4.0, self.ink.alpha(0.4), true),
            Tool::Line => b.line(&[a, z], self.width, self.ink, false),
            Tool::Arrow => b.arrow(a, z, self.width, self.ink),
            Tool::Box => b.round_edge(x, y, w, h, 2.0, self.width.min(w / 2.0).min(h / 2.0), self.ink),
            Tool::Ellipse => b.ellipse(x, y, w, h, self.width, self.ink),
            Tool::Eraser => {
                b.rub(&self.at, self.width * 5.0);
            }
            Tool::Number => {
                let r = 11.0 + self.width * 1.5;
                b.dot(z.0, z.1, r, self.ink);
                b.text_in(&self.text, (z.0 - r, z.1 - r, r * 2.0, r * 2.0), 0.5, (r * 1.15) as i32, true, over(self.ink));
            }
            Tool::Text => {
                let size = self.size();
                for (n, line) in self.text.split('\n').enumerate() {
                    b.text(&paint::text(line, size, true), a.0 as i32, a.1 as i32 + n as i32 * size * 5 / 4, self.ink);
                }
            }
        }
    }

    fn size(&self) -> i32 {
        16 + self.width as i32 * 3
    }
}

/// Black or white, to be read on `i`.
fn over(i: Ink) -> Ink {
    let light = 0.3 * i.0 as f32 + 0.59 * i.1 as f32 + 0.11 * i.2 as f32;
    if light > 150.0 { Ink(20, 20, 20, 1.0) } else { Ink::WHITE }
}

struct State {
    tool: Tool,
    ink: Ink,
    width: f32,
    marks: Vec<Mark>,
    undone: Vec<Mark>,
    now: Option<Mark>,
    board: bool,
    /// Changed since the sheet was drawn: all of it, or just what is being drawn.
    all_new: bool,
    sheet: HWND,
    palette: HWND,
}

impl State {
    fn keep(&mut self) {
        if let Some(m) = self.now.take()
            && (m.tool != Tool::Text || !m.text.trim().is_empty())
        {
            self.marks.push(m);
            self.undone.clear();
        }
        self.all_new = true;
    }

    fn undo(&mut self) {
        self.keep();
        if let Some(m) = self.marks.pop() {
            self.undone.push(m);
        }
    }

    fn redo(&mut self) {
        if let Some(m) = self.undone.pop() {
            self.marks.push(m);
            self.all_new = true;
        }
    }

    fn press(&mut self, p: (f32, f32)) {
        self.keep();
        let mut m = Mark { tool: self.tool, at: vec![p], ink: self.ink, width: self.width, text: String::new() };
        if m.tool == Tool::Number {
            m.text = (self.marks.iter().filter(|m| m.tool == Tool::Number).count() + 1).to_string();
        }
        self.now = (m.tool != Tool::Pointer).then_some(m);
    }

    fn drag(&mut self, p: (f32, f32), straight: bool) {
        let Some(m) = &mut self.now else { return };
        let mut p = p;
        match m.tool {
            Tool::Pen | Tool::Highlighter | Tool::Eraser => m.at.push(p),
            Tool::Number | Tool::Text => m.at = vec![p],
            _ => {
                let a = m.at[0];
                // Shift: a level line, a square, a circle.
                if straight {
                    let (dx, dy) = (p.0 - a.0, p.1 - a.1);
                    p = if matches!(m.tool, Tool::Line | Tool::Arrow) {
                        if dx.abs() > dy.abs() { (p.0, a.1) } else { (a.0, p.1) }
                    } else {
                        let k = dx.abs().max(dy.abs());
                        (a.0 + k.copysign(dx), a.1 + k.copysign(dy))
                    };
                }
                m.at = vec![a, p];
            }
        }
    }

    fn typed(&mut self, c: char) -> bool {
        let Some(m) = self.now.as_mut().filter(|m| m.tool == Tool::Text) else { return false };
        match c {
            '\u{8}' => {
                m.text.pop();
            }
            '\r' => m.text.push('\n'),
            c if !c.is_control() => m.text.push(c),
            _ => return false,
        }
        true
    }
}

pub struct Drawing {
    rx: mpsc::Receiver<()>,
    _thread: layer::Thread,
}

impl Drawing {
    /// On the screen `on`, with the palette at its bottom.
    pub fn start(on: Region, look: Palette, wake: impl Fn() + Send + 'static) -> Drawing {
        let (tx, rx) = mpsc::channel();
        let thread = layer::Thread::start("recorder drawing", move || {
            let st = Rc::new(RefCell::new(State {
                tool: Tool::Pen,
                ink: COLORS[0],
                width: WIDTHS[1],
                marks: Vec::new(),
                undone: Vec::new(),
                now: None,
                board: false,
                all_new: true,
                sheet: std::ptr::null_mut(),
                palette: std::ptr::null_mut(),
            }));
            let tell: Rc<dyn Fn()> = Rc::new(move || {
                let _ = tx.send(());
                wake();
                layer::quit();
            });
            let Some(surface) = Surface::new(on.w, on.h) else { return tell() };
            let sheet = Rc::new(RefCell::new(Sheet { st: st.clone(), on, surface, done: Vec::new(), high: None, tell: tell.clone() }));
            let h = layer::window(0, sheet);
            let zoom = paint::zoom_at(on.center().0, on.center().1);
            let bar = Rc::new(RefCell::new(Bar { st: st.clone(), look, zoom, at: None, on, hover: None, down: None, drag: None, tell }));
            let p = layer::window(WS_EX_NOACTIVATE, bar);
            paint::hide_from_capture(p);
            {
                let mut s = st.borrow_mut();
                (s.sheet, s.palette) = (h, p);
            }
            unsafe {
                SendMessageW(h, DRAW, 0, 0);
                ShowWindow(h, SW_SHOW);
                SetForegroundWindow(h);
                SendMessageW(p, DRAW, 0, 0);
                ShowWindow(p, SW_SHOWNOACTIVATE);
            }
        });
        Drawing { rx, _thread: thread }
    }

    pub fn closed(&self) -> bool {
        !matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}

const DRAW: u32 = WM_APP + 2;

struct Sheet {
    st: Rc<RefCell<State>>,
    on: Region,
    surface: Surface,
    /// The pixels of everything finished.
    done: Vec<u8>,
    /// Half of a character typed in two parts (an emoji).
    high: Option<u16>,
    tell: Rc<dyn Fn()>,
}

impl Sheet {
    fn draw(&mut self, hwnd: HWND) {
        let mut s = self.st.borrow_mut();
        let mut b = self.surface.brush();
        if std::mem::take(&mut s.all_new) || self.done.is_empty() {
            let (w, h) = (b.w, b.h);
            b.wipe();
            s.marks.iter().for_each(|m| m.paint(&mut b));
            // The board lies under what is drawn; and where nothing is, the mouse must still
            // be caught.
            let under = if s.board { [255u8, 255, 255, 255] } else { [0, 0, 0, 1] };
            for p in b.px[..(w * h * 4) as usize].chunks_exact_mut(4) {
                let left = 255 - p[3] as u32;
                if left == 255 {
                    p.copy_from_slice(&under);
                } else if s.board {
                    p.iter_mut().for_each(|v| *v = (*v as u32 + left).min(255) as u8);
                }
            }
            self.done.clear();
            self.done.extend_from_slice(b.px);
        } else {
            b.px.copy_from_slice(&self.done);
        }
        if let Some(m) = &s.now {
            m.paint(&mut b);
            if m.tool == Tool::Text {
                // Where the next letter goes.
                let line = m.text.rsplit('\n').next().unwrap_or("");
                let n = m.text.matches('\n').count() as i32;
                let size = m.size();
                let x = m.at[0].0 as i32 + paint::text(line, size, true).w;
                b.set(x, m.at[0].1 as i32 + n * size * 5 / 4, 2, size * 5 / 4, m.ink);
            }
        }
        drop(s);
        self.surface.show(hwnd, self.on.x, self.on.y, 1.0);
    }
}

fn held(key: u16) -> bool {
    unsafe { GetKeyState(key as i32) < 0 }
}

impl Handler for Sheet {
    fn on(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let p = || {
            let (x, y) = layer::point(l);
            (x as f32, y as f32)
        };
        match msg {
            DRAW => {
                // With "Use the mouse" clicks go through to what is under the sheet.
                let through = self.st.borrow().tool == Tool::Pointer;
                unsafe {
                    let e = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                    let n = if through { e | WS_EX_TRANSPARENT } else { e & !WS_EX_TRANSPARENT };
                    if n != e {
                        SetWindowLongW(hwnd, GWL_EXSTYLE, n as i32);
                    }
                }
                self.draw(hwnd);
            }
            WM_SETCURSOR => {
                layer::cursor(if self.st.borrow().tool == Tool::Text { IDC_IBEAM } else { IDC_CROSS });
                return Some(1);
            }
            WM_LBUTTONDOWN => {
                self.st.borrow_mut().press(p());
                unsafe {
                    SetCapture(hwnd);
                    SetForegroundWindow(hwnd);
                    // Its palette stays above it.
                    let bar = self.st.borrow().palette;
                    SetWindowPos(bar, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                self.draw(hwnd);
            }
            WM_MOUSEMOVE if w & 1 != 0 && self.st.borrow().now.is_some() => {
                self.st.borrow_mut().drag(p(), held(VK_SHIFT));
                self.draw(hwnd);
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                let mut s = self.st.borrow_mut();
                if s.now.as_ref().is_some_and(|m| m.tool != Tool::Text) {
                    s.keep();
                }
                drop(s);
                self.draw(hwnd);
            }
            WM_KEYDOWN => {
                let mut s = self.st.borrow_mut();
                match (w as u16, held(VK_CONTROL)) {
                    (VK_ESCAPE, _) if s.now.is_some() => s.keep(),
                    (VK_ESCAPE, _) => {
                        drop(s);
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                        (self.tell)();
                        return Some(0);
                    }
                    (VK_Z, true) => s.undo(),
                    (VK_Y, true) => s.redo(),
                    _ => return None,
                }
                drop(s);
                self.draw(hwnd);
            }
            WM_CHAR => {
                let unit = w as u16;
                let c = match self.high.take() {
                    Some(h) => char::decode_utf16([h, unit]).next().and_then(Result::ok),
                    None if (0xD800..0xDC00).contains(&unit) => {
                        self.high = Some(unit);
                        None
                    }
                    None => char::from_u32(unit as u32),
                };
                if let Some(c) = c
                    && self.st.borrow_mut().typed(c)
                {
                    self.draw(hwnd);
                }
            }
            WM_CLOSE => (self.tell)(),
            _ => return None,
        }
        Some(0)
    }
}

// ---- The palette -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    Tool(usize),
    Width(usize),
    Color(usize),
    Board,
    Undo,
    Redo,
    Clear,
    Close,
}

struct Bar {
    st: Rc<RefCell<State>>,
    look: Palette,
    zoom: f32,
    at: Option<(i32, i32)>,
    on: Region,
    hover: Option<Button>,
    down: Option<Button>,
    drag: Option<((i32, i32), (i32, i32))>,
    tell: Rc<dyn Fn()>,
}

/// Each button's place at 96 dpi: x and width; a gap between the groups.
fn places() -> (Vec<(Button, f32, f32)>, f32) {
    let mut x = 6.0;
    let mut v = Vec::new();
    let mut put = |x: &mut f32, b, w: f32| {
        v.push((b, *x, w));
        *x += w;
    };
    (0..TOOLS.len()).for_each(|i| put(&mut x, Button::Tool(i), 30.0));
    x += 9.0;
    (0..WIDTHS.len()).for_each(|i| put(&mut x, Button::Width(i), 24.0));
    x += 9.0;
    (0..COLORS.len()).for_each(|i| put(&mut x, Button::Color(i), 22.0));
    x += 9.0;
    for b in [Button::Board, Button::Undo, Button::Redo, Button::Clear, Button::Close] {
        put(&mut x, b, 30.0);
    }
    (v, x + 6.0)
}

const HIGH: f32 = 40.0;

impl Bar {
    fn name(b: Button) -> &'static str {
        match b {
            Button::Tool(i) => TOOLS[i].2,
            Button::Width(_) => "Width",
            Button::Color(_) => "Colour",
            Button::Board => "White board",
            Button::Undo => "Undo (Ctrl+Z)",
            Button::Redo => "Redo (Ctrl+Y)",
            Button::Clear => "Clear all",
            Button::Close => "Close (Esc)",
        }
    }

    fn draw(&mut self, hwnd: HWND) {
        let z = self.zoom;
        let (list, wide) = places();
        // The name of the button under the pointer goes over the bar.
        let tip = 26.0;
        let (w, h) = ((wide * z).round() as i32, ((HIGH + tip) * z).round() as i32);
        let at = *self.at.get_or_insert((self.on.x + (self.on.w - w) / 2, self.on.y + self.on.h - h - (70.0 * z) as i32));
        let Some(mut f) = Surface::new(w, h) else { return };
        let mut b = f.brush();
        b.wipe();
        let l = &self.look;
        let top = tip * z;
        b.round(0.0, top, w as f32, HIGH * z, 10.0 * z, Ink::of(l.bg));
        b.round_edge(0.0, top, w as f32, HIGH * z, 10.0 * z, 1.0, Ink::of(l.border));
        let s = self.st.borrow();
        for &(i, x, iw) in &list {
            let (x, iw, mid) = (x * z, iw * z, top + HIGH * z / 2.0);
            let hot = self.hover == Some(i);
            let give = if hot && self.down == Some(i) { 0.03 * iw } else { 0.0 };
            let on = match i {
                Button::Tool(n) => TOOLS[n].0 == s.tool,
                Button::Width(n) => WIDTHS[n] == s.width,
                Button::Board => s.board,
                _ => false,
            };
            let face = if on { Some(l.accent) } else if hot { Some(l.hover) } else { None };
            if let (Some(c), false) = (face, matches!(i, Button::Color(_))) {
                let k = iw.min(30.0 * z) - 2.0 * give;
                b.round(x + 1.0 + give, mid - k / 2.0, iw - 2.0 - 2.0 * give, k, 6.0 * z, Ink::of(c));
            }
            let ink = Ink::of(if on { l.on_accent } else { l.text });
            let icon = |b: &mut Brush<'_, [u8]>, p: Icon, a: f32| b.icon(p, x + (iw - 17.0 * z) / 2.0, mid - 8.5 * z, 17.0 * z, ink.alpha(a));
            let dim = |yes: bool| if yes { 1.0 } else { 0.4 };
            match i {
                Button::Tool(n) => icon(&mut b, TOOLS[n].1, 1.0),
                Button::Width(n) => b.dot(x + iw / 2.0, mid, (2.0 + n as f32 * 1.8) * z, ink),
                Button::Color(n) => {
                    let r = (if hot { 8.0 } else { 7.5 }) * z - give;
                    b.dot(x + iw / 2.0, mid, r, COLORS[n]);
                    b.ellipse(x + iw / 2.0 - r, mid - r, r * 2.0, r * 2.0, 1.0, Ink::of(l.border));
                    if COLORS[n] == s.ink {
                        let r = r + 2.5 * z;
                        b.ellipse(x + iw / 2.0 - r, mid - r, r * 2.0, r * 2.0, 1.5 * z, Ink::of(l.text));
                    }
                }
                Button::Board => icon(&mut b, Icon::Board, 1.0),
                Button::Undo => icon(&mut b, Icon::Undo, dim(!s.marks.is_empty() || s.now.is_some())),
                Button::Redo => icon(&mut b, Icon::Redo, dim(!s.undone.is_empty())),
                Button::Clear => icon(&mut b, Icon::Trash, dim(!s.marks.is_empty())),
                Button::Close => icon(&mut b, Icon::Close, 1.0),
            }
        }
        if let Some((i, x, iw)) = self.hover.and_then(|h| list.iter().find(|l| l.0 == h)) {
            let t = paint::text(Self::name(*i), (12.0 * z) as i32, false);
            let tw = t.w as f32 + 16.0 * z;
            let x = (x * z + iw * z / 2.0 - tw / 2.0).clamp(0.0, w as f32 - tw);
            b.round(x, 0.0, tw, 21.0 * z, 5.0 * z, Ink(18, 18, 20, 0.92));
            b.text(&t, (x + 8.0 * z) as i32, ((21.0 * z - t.h as f32) / 2.0) as i32, Ink::WHITE);
        }
        drop(s);
        f.show(hwnd, at.0, at.1, 1.0);
    }

    fn hit(&self, (x, y): (i32, i32)) -> Option<Button> {
        let (x, y) = (x as f32 / self.zoom, y as f32 / self.zoom);
        (y >= 26.0).then(|| places().0.into_iter().find(|(_, a, w)| x >= *a && x < a + w)).flatten().map(|b| b.0)
    }
}

impl Handler for Bar {
    fn on(&mut self, hwnd: HWND, msg: u32, _: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            DRAW => self.draw(hwnd),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as LRESULT),
            WM_SETCURSOR => {
                layer::cursor(IDC_ARROW);
                return Some(1);
            }
            WM_MOUSEMOVE => {
                if let Some((from, at)) = self.drag {
                    let (x, y) = screen::pointer();
                    self.at = Some((at.0 + x - from.0, at.1 + y - from.1));
                    self.draw(hwnd);
                } else {
                    let h = self.hit(layer::point(l));
                    if h != self.hover {
                        self.hover = h;
                        self.draw(hwnd);
                    }
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe { TrackMouseEvent(&mut t) };
                }
            }
            0x02A3 => {
                self.hover = None;
                self.draw(hwnd);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                self.down = self.hit(layer::point(l));
                if self.down.is_none() {
                    self.drag = self.at.map(|a| (screen::pointer(), a));
                }
                unsafe { SetCapture(hwnd) };
                self.draw(hwnd);
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                self.drag = None;
                let down = self.down.take();
                if let Some(i) = down.filter(|d| self.hit(layer::point(l)) == Some(*d)) {
                    let mut s = self.st.borrow_mut();
                    // The colour and the width also of a text being typed.
                    match i {
                        Button::Color(n) => {
                            s.ink = COLORS[n];
                            if let Some(m) = &mut s.now {
                                m.ink = COLORS[n];
                            }
                        }
                        Button::Width(n) => {
                            s.width = WIDTHS[n];
                            if let Some(m) = &mut s.now {
                                m.width = WIDTHS[n];
                            }
                        }
                        Button::Tool(n) => {
                            s.keep();
                            s.tool = TOOLS[n].0;
                        }
                        Button::Board => {
                            s.board = !s.board;
                            s.all_new = true;
                        }
                        Button::Undo => s.undo(),
                        Button::Redo => s.redo(),
                        Button::Clear => {
                            s.now = None;
                            s.marks.clear();
                            s.undone.clear();
                            s.all_new = true;
                        }
                        Button::Close => {
                            drop(s);
                            (self.tell)();
                            return Some(0);
                        }
                    }
                    let sheet = s.sheet;
                    drop(s);
                    unsafe { SendMessageW(sheet, DRAW, 0, 0) };
                }
                self.draw(hwnd);
            }
            _ => return None,
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State { tool: Tool::Pen, ink: COLORS[0], width: 6.0, marks: vec![], undone: vec![], now: None, board: false, all_new: false, sheet: std::ptr::null_mut(), palette: std::ptr::null_mut() }
    }

    #[test]
    fn marks_are_made_undone_and_redone() {
        let mut s = state();
        s.press((1.0, 1.0));
        s.drag((5.0, 5.0), false);
        s.keep();
        s.tool = Tool::Box;
        s.press((10.0, 10.0));
        s.drag((40.0, 25.0), true);
        assert_eq!(s.now.as_ref().unwrap().at, [(10.0, 10.0), (40.0, 40.0)]);
        s.keep();
        s.undo();
        assert_eq!((s.marks.len(), s.undone.len()), (1, 1));
        s.redo();
        s.undo();
        // Something new after an undo: that can't be redone any more.
        s.tool = Tool::Number;
        s.press((3.0, 3.0));
        s.keep();
        s.press((9.0, 3.0));
        s.keep();
        assert_eq!((s.undone.len(), s.marks.last().unwrap().text.as_str()), (0, "2"));
    }

    #[test]
    fn text_is_typed_and_an_empty_one_is_dropped() {
        let mut s = state();
        s.tool = Tool::Text;
        assert!(!s.typed('a'));
        s.press((1.0, 1.0));
        "আম🙂\r x\u{8}".chars().for_each(|c| assert!(s.typed(c)));
        assert_eq!(s.now.as_ref().unwrap().text, "আম🙂\n ");
        s.press((5.0, 5.0));
        assert_eq!(s.marks.len(), 1);
        s.keep();
        assert_eq!(s.marks.len(), 1);
    }

    #[test]
    fn every_mark_draws_even_where_it_has_no_size() {
        let mut px = vec![0u8; 100 * 100 * 4];
        for (tool, ..) in TOOLS {
            for at in [vec![(50.0, 50.0)], vec![(50.0, 50.0), (50.0, 50.0)], vec![(-20.0, 90.0), (150.0, -9.0)]] {
                let m = Mark { tool, at, ink: COLORS[1], width: 12.0, text: "7".into() };
                m.paint(&mut Brush { w: 100, h: 100, px: &mut px[..] });
            }
        }
        assert!(px.iter().any(|p| *p > 0));
    }
}
