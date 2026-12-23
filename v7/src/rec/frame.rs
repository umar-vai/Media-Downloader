//! What is being recorded, shown on the screen: a border around the area (drag it to resize or
//! move) and a bar with the buttons. Neither is in the recording: the border lies outside the
//! area, and Windows leaves the bar out of screen captures.
//!
//! The bar's Pause and Stop go straight to the recording, not through the app's window.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::capture::window_rect;
use super::layer::{self, Handler};
use super::paint::{self, Ink, Surface};
use super::screen::{self, Mode, Region};
use super::session::{Session, State};
use super::sound::Sources;
use crate::icons::Icon;
use crate::ui::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Record,
    Stop,
    Shot,
    Draw,
    Close,
    Pick,
    Mode(Mode),
    /// Bring the recorder's window.
    Window,
    /// Moved or resized by hand, or given a size.
    Area(Region),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Area,
    /// Around a window, which it follows.
    Window(isize),
    /// The bar alone, at the top of a screen.
    Bar,
}

/// What it is to show.
#[derive(Clone)]
pub struct Shown {
    pub kind: Kind,
    /// The area; with [`Kind::Bar`], the screen.
    pub area: Region,
    /// What the bar says is recorded.
    pub name: String,
    pub recent: Vec<Region>,
    pub session: Option<Arc<Session>>,
    pub sources: Option<Arc<Sources>>,
    pub drawing: bool,
    pub can_draw: bool,
    /// Off the screen for now (another area is being chosen, a screenshot).
    pub hidden: bool,
    /// The count before a recording: seconds left.
    pub count: Option<u32>,
    pub key: String,
    pub look: Palette,
}

pub struct Frame {
    shown: Arc<Mutex<Shown>>,
    rx: mpsc::Receiver<Command>,
    thread: Option<layer::Thread>,
    bar: Arc<Mutex<isize>>,
}

const TOLD: u32 = WM_APP + 1;

impl Frame {
    pub fn show(shown: Shown, wake: impl Fn() + Send + 'static) -> Frame {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(shown));
        let bar = Arc::new(Mutex::new(0));
        let (s, b) = (shared.clone(), bar.clone());
        let thread = layer::Thread::start("recorder frame", move || {
            let tell: Rc<dyn Fn(Command)> = Rc::new(move |c| {
                let _ = tx.send(c);
                wake();
            });
            let border = Rc::new(RefCell::new(Border { shown: s.clone(), surface: None, last: None, drag: None, tell: tell.clone() }));
            let bw = layer::window(WS_EX_NOACTIVATE, border.clone());
            let bar = Rc::new(RefCell::new(Bar { shown: s, surface: None, items: Vec::new(), hover: None, down: None, last: None, at: (0, 0), drag: None, levels: [0.0; 2], tell, border: bw }));
            let h = layer::window(WS_EX_NOACTIVATE, bar.clone());
            paint::hide_from_capture(h);
            paint::hide_from_capture(bw);
            *b.lock().unwrap() = h as isize;
            unsafe {
                PostMessageW(h, TOLD, 0, 0);
                SetTimer(h, 1, 33, None);
            }
        });
        Frame { shown: shared, rx, thread: Some(thread), bar }
    }

    pub fn change(&self, f: impl FnOnce(&mut Shown)) {
        f(&mut self.shown.lock().unwrap());
        let h = *self.bar.lock().unwrap();
        if h != 0 {
            unsafe { PostMessageW(h as HWND, TOLD, 0, 0) };
        }
    }

    /// Where it is now (it can be moved by hand).
    pub fn area(&self) -> Region {
        self.shown.lock().unwrap().area
    }

    pub fn command(&self) -> Option<Command> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.thread.take();
    }
}

impl Shown {
    fn state(&self) -> Option<State> {
        self.session.as_ref().map(|s| s.state()).filter(|s| *s != State::Done)
    }
}

// ---- The border ------------------------------------------------------------------------------

/// How far around the area it can be taken hold of.
const GRIP: i32 = 8;

/// Which sides a drag moves: left, top, right, bottom.
type Sides = [bool; 4];
const WHOLE: Sides = [true; 4];

fn drag_area(r: Region, sides: Sides, (dx, dy): (i32, i32), all: Region) -> Region {
    if sides == WHOLE {
        return Region { x: r.x + dx, y: r.y + dy, ..r }.moved_into(all);
    }
    let (mut l, mut t, mut rr, mut b) = (r.x, r.y, r.x + r.w, r.y + r.h);
    if sides[0] {
        l = (l + dx).clamp(all.x, rr - screen::LEAST);
        l += (rr - l) % 2;
    }
    if sides[1] {
        t = (t + dy).clamp(all.y, b - screen::LEAST);
        t += (b - t) % 2;
    }
    if sides[2] {
        rr = (rr + dx).clamp(l + screen::LEAST, all.x + all.w);
        rr -= (rr - l) % 2;
    }
    if sides[3] {
        b = (b + dy).clamp(t + screen::LEAST, all.y + all.h);
        b -= (b - t) % 2;
    }
    Region { x: l, y: t, w: rr - l, h: b - t }
}

struct Border {
    shown: Arc<Mutex<Shown>>,
    surface: Option<Surface>,
    last: Option<(Region, Ink, bool)>,
    drag: Option<(Sides, (i32, i32), Region)>,
    tell: Rc<dyn Fn(Command)>,
}

impl Border {
    fn refresh(&mut self, hwnd: HWND) {
        let (r, ink, free) = {
            let s = self.shown.lock().unwrap();
            if s.hidden || s.kind == Kind::Bar {
                self.last = None;
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                return;
            }
            let state = s.state();
            let ink = match state {
                Some(State::Paused) => s.look.warn,
                Some(_) => s.look.error,
                None => s.look.accent,
            };
            (s.area, Ink::of(ink), state.is_none() && s.kind == Kind::Area)
        };
        let now = Some((r, ink, free));
        if self.last == now {
            return;
        }
        let same_look = self.last.is_some_and(|l| (l.0.w, l.0.h, l.1, l.2) == (r.w, r.h, ink, free));
        let shown_before = self.last.is_some();
        self.last = now;
        let (w, h) = (r.w + 2 * GRIP, r.h + 2 * GRIP);
        if self.surface.as_ref().is_none_or(|s| (s.w, s.h) != (w, h)) {
            self.surface = Surface::new(w, h);
        } else if same_look {
            unsafe { SetWindowPos(hwnd, HWND_TOPMOST, r.x - GRIP, r.y - GRIP, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
            return;
        }
        let Some(s) = &mut self.surface else { return };
        let mut b = s.brush();
        b.wipe();
        // Nearly clear, but there for the mouse.
        b.set(0, 0, w, h, Ink(0, 0, 0, 0.005));
        let e = 2;
        b.set(GRIP - e, GRIP - e, r.w + 2 * e, r.h + 2 * e, ink);
        b.set(GRIP, GRIP, r.w, r.h, Ink(0, 0, 0, 0.0));
        if free {
            let k = 7;
            for x in [GRIP - k, w / 2 - k / 2, w - GRIP] {
                for y in [GRIP - k, h / 2 - k / 2, h - GRIP] {
                    if (x, y) != (w / 2 - k / 2, h / 2 - k / 2) {
                        b.set(x, y, k, k, ink);
                        b.set(x + 1, y + 1, k - 2, k - 2, Ink::WHITE);
                    }
                }
            }
            // The middle ones lie over the area's edge line, not in the area.
            b.set(GRIP, GRIP, r.w, r.h, Ink(0, 0, 0, 0.0));
        }
        s.show(hwnd, r.x - GRIP, r.y - GRIP, 1.0);
        if !shown_before {
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
    }

    fn sides(&self, (x, y): (i32, i32)) -> Option<Sides> {
        let (r, _, free) = self.last?;
        if !free {
            return Some(WHOLE);
        }
        let k = 22;
        let (w, h) = (r.w + 2 * GRIP, r.h + 2 * GRIP);
        let near = [x < GRIP, y < GRIP, x >= w - GRIP, y >= h - GRIP];
        // Near a corner both sides go.
        let c = [x < k, y < k, x >= w - k, y >= h - k];
        let across = near[0] || near[2];
        let along = near[1] || near[3];
        Some([near[0] || along && c[0], near[1] || across && c[1], near[2] || along && c[2], near[3] || across && c[3]])
    }
}

/// Move the area (a recording goes along), and tell.
fn moved(shown: &Mutex<Shown>, r: Region) {
    let mut s = shown.lock().unwrap();
    s.area = r;
    if let Some(x) = &s.session {
        x.move_to(r);
    }
}

impl Handler for Border {
    fn on(&mut self, hwnd: HWND, msg: u32, _: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            TOLD => self.refresh(hwnd),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as LRESULT),
            WM_SETCURSOR => {
                let (x, y) = screen::pointer();
                let (r, ..) = self.last?;
                let fixed = matches!(self.shown.lock().unwrap().kind, Kind::Window(_));
                let s = self.drag.as_ref().map(|d| d.0).or(self.sides((x - r.x + GRIP, y - r.y + GRIP)))?;
                layer::cursor(match s {
                    _ if fixed => IDC_ARROW,
                    WHOLE => IDC_SIZEALL,
                    [true, true, ..] | [_, _, true, true] => IDC_SIZENWSE,
                    [true, _, _, true] | [_, true, true, _] => IDC_SIZENESW,
                    [true, ..] | [_, _, true, _] => IDC_SIZEWE,
                    _ => IDC_SIZENS,
                });
                return Some(1);
            }
            WM_LBUTTONDOWN => {
                if matches!(self.shown.lock().unwrap().kind, Kind::Window(_)) {
                    return Some(0);
                }
                if let (Some(s), Some((r, ..))) = (self.sides(layer::point(l)), self.last) {
                    self.drag = Some((s, screen::pointer(), r));
                    unsafe { SetCapture(hwnd) };
                }
            }
            WM_MOUSEMOVE => {
                if let Some((sides, from, r)) = self.drag {
                    let (x, y) = screen::pointer();
                    moved(&self.shown, drag_area(r, sides, (x - from.0, y - from.1), screen::desktop()));
                    self.refresh(hwnd);
                }
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if self.drag.take().is_some() {
                    unsafe { ReleaseCapture() };
                    (self.tell)(Command::Area(self.shown.lock().unwrap().area));
                }
            }
            _ => return None,
        }
        Some(0)
    }
}

// ---- The bar ---------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Menu,
    Screen,
    Pick,
    Size,
    Levels,
    Time,
    Record,
    Pause,
    Resume,
    Stop,
    Shot,
    Draw,
    Move,
    Close,
    Space,
}

/// The items from left to right, and how wide each is (at 96 dpi).
fn items(s: &Shown, state: Option<State>) -> Vec<(Item, f32)> {
    use Item::*;
    let own = s.kind == Kind::Area;
    match state {
        None => {
            let mut v = vec![(Menu, 30.0)];
            if own {
                v.extend([(Screen, 30.0), (Pick, 30.0)]);
            }
            v.extend([(Size, if own { 104.0 } else { 150.0 }), (Space, 118.0), (Levels, 22.0), (Record, 68.0), (Shot, 30.0), (Draw, 30.0)]);
            if own {
                v.push((Move, 24.0));
            }
            v.push((Close, 30.0));
            v
        }
        Some(State::Paused) => with_move(vec![(Time, 146.0), (Space, 96.0), (Levels, 22.0), (Resume, 30.0), (Stop, 68.0), (Shot, 30.0), (Draw, 30.0)], own),
        Some(State::Recording) => with_move(vec![(Time, 146.0), (Space, 96.0), (Levels, 22.0), (Pause, 30.0), (Stop, 68.0), (Shot, 30.0), (Draw, 30.0)], own),
        Some(_) => vec![(Time, 146.0)],
    }
}

fn with_move(mut v: Vec<(Item, f32)>, own: bool) -> Vec<(Item, f32)> {
    if own {
        v.push((Item::Move, 24.0));
    }
    v
}

const BAR: f32 = 38.0;
const EDGE: f32 = 5.0;

/// Where the bar goes: above the area, else below it, else in it at the top; on its screen.
fn bar_place(kind: Kind, r: Region, (w, h): (i32, i32), m: Region) -> (i32, i32) {
    if kind == Kind::Bar {
        return (r.x + (r.w - w) / 2, r.y);
    }
    let gap = GRIP;
    let y = if r.y - gap - h >= m.y {
        r.y - gap - h
    } else if r.y + r.h + gap + h <= m.y + m.h {
        r.y + r.h + gap
    } else {
        (r.y + 4).max(m.y)
    };
    ((r.x + (r.w - w) / 2).clamp(m.x, (m.x + m.w - w).max(m.x)), y)
}

#[derive(Clone, PartialEq)]
struct Drawn {
    place: (i32, i32, i32, i32),
    texts: (String, String),
    state: Option<State>,
    hover: Option<Item>,
    down: Option<Item>,
    levels: [i32; 2],
    drawing: bool,
    look: Palette,
}

struct Bar {
    shown: Arc<Mutex<Shown>>,
    surface: Option<Surface>,
    /// Each item and its left and right side.
    items: Vec<(Item, i32, i32)>,
    hover: Option<Item>,
    down: Option<Item>,
    last: Option<Drawn>,
    at: (i32, i32),
    drag: Option<((i32, i32), Region)>,
    levels: [f32; 2],
    tell: Rc<dyn Fn(Command)>,
    border: HWND,
}

pub fn clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn size_text(b: u64) -> String {
    match b {
        0..1_048_576 => format!("{} KB", b / 1024),
        _ if b < 1 << 30 => format!("{:.1} MB", b as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", b as f64 / (1u64 << 30) as f64),
    }
}

impl Bar {
    fn refresh(&mut self, hwnd: HWND) {
        let s = self.shown.lock().unwrap().clone();
        if let Kind::Window(h) = s.kind
            && let Some(r) = window_rect(h)
            && r != s.area
        {
            self.shown.lock().unwrap().area = r;
            return self.refresh(hwnd);
        }
        unsafe { SendMessageW(self.border, TOLD, 0, 0) };
        if s.hidden || s.count.is_some() {
            if self.last.take().is_some() {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            return;
        }
        let state = s.state();
        let zoom = paint::zoom_at(s.area.center().0, s.area.center().1);
        let px = |v: f32| (v * zoom).round() as i32;
        let list = items(&s, state);
        let (w, h) = (px(list.iter().map(|i| i.1).sum::<f32>() + EDGE * 2.0), px(BAR));
        let mut x = px(EDGE);
        self.items = list
            .iter()
            .map(|&(i, iw)| {
                let from = x;
                x += px(iw);
                (i, from, x)
            })
            .collect();
        let (cx, cy) = s.area.center();
        let m = screen::screen_at(&screen::monitors(), cx, cy).map_or(s.area, |m| m.rect());
        let (bx, by) = bar_place(s.kind, s.area, (w, h), m);

        // The levels fall slower than they rise, so that they can be read.
        let (a, b) = s.sources.as_ref().map_or((0.0, 0.0), |s| s.levels());
        for (l, n) in self.levels.iter_mut().zip([a, b]) {
            *l = n.max(*l * 0.86);
        }
        let high = h as f32 - 16.0 * zoom;
        let bars = self.levels.map(|l| (meter(l) * high).round() as i32);
        let texts = match state {
            None => (if s.kind == Kind::Area { format!("{} × {}", s.area.w, s.area.h) } else { s.name.clone() }, String::new()),
            Some(State::Saving) => ("Saving…".into(), String::new()),
            Some(State::Starting) => ("Starting…".into(), String::new()),
            _ => s.session.as_ref().map(|x| (clock(x.elapsed()), size_text(x.bytes()))).unwrap_or_default(),
        };
        let now = Drawn { place: (bx, by, w, h), texts, state, hover: self.hover, down: self.down, levels: bars, drawing: s.drawing, look: s.look };
        if self.last.as_ref() == Some(&now) {
            return;
        }
        let first = self.last.is_none();
        let only_moved = self.last.as_ref().is_some_and(|l| Drawn { place: (bx, by, l.place.2, l.place.3), ..l.clone() } == now);
        self.at = (bx, by);
        self.last = Some(now.clone());
        if only_moved {
            unsafe { SetWindowPos(hwnd, HWND_TOPMOST, bx, by, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
            return;
        }
        if self.surface.as_ref().is_none_or(|s| (s.w, s.h) != (w, h)) {
            self.surface = Surface::new(w, h);
        }
        self.paint(&s, &now, zoom);
        if let Some(f) = &self.surface {
            f.show(hwnd, bx, by, 1.0);
        }
        if first {
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
    }

    fn paint(&mut self, s: &Shown, d: &Drawn, zoom: f32) {
        let Some(f) = &mut self.surface else { return };
        let (w, h) = (f.w as f32, f.h as f32);
        let look = &s.look;
        let (text, muted, accent, red) = (Ink::of(look.text), Ink::of(look.muted), Ink::of(look.accent), Ink::of(look.error));
        let mut b = f.brush();
        b.wipe();
        let round = 9.0 * zoom;
        if s.kind == Kind::Bar {
            // Hanging from the screen's top edge.
            b.round(0.0, -round, w, h + round, round, Ink::of(look.bg));
            b.round_edge(0.0, -round, w, h + round, round, 1.0, Ink::of(look.border));
        } else {
            b.round(0.0, 0.0, w, h, round, Ink::of(look.bg));
            b.round_edge(0.0, 0.0, w, h, round, 1.0, Ink::of(look.border));
        }
        let pad = 4.0 * zoom;
        let icon = 17.0 * zoom;
        let small = (12.5 * zoom).round() as i32;
        for &(i, x1, x2) in &self.items {
            let (x, iw) = (x1 as f32, (x2 - x1) as f32);
            let (hot, down) = (d.hover == Some(i), d.down == Some(i) && d.hover == Some(i));
            let face = |b: &mut paint::Brush<'_, [u8]>, ink: Ink| {
                // Pressed, it gives a little.
                let k = if down { 0.03 * iw } else { 0.0 };
                b.round(x + k + 1.0, pad + k, iw - 2.0 * k - 2.0, h - 2.0 * pad - 2.0 * k, 6.0 * zoom, ink);
            };
            let pic = match i {
                Item::Menu => Some(Icon::Menu),
                Item::Screen => Some(Icon::Screen),
                Item::Pick => Some(Icon::Area),
                Item::Shot => Some(Icon::Camera),
                Item::Draw => Some(Icon::Pencil),
                Item::Close => Some(Icon::Close),
                Item::Pause => Some(Icon::Pause),
                Item::Resume => Some(Icon::Play),
                Item::Move => Some(Icon::Move),
                _ => None,
            };
            if let Some(p) = pic {
                let on = i == Item::Draw && d.drawing;
                if on {
                    face(&mut b, accent);
                } else if hot && i != Item::Move {
                    face(&mut b, Ink::of(if down { look.hover_strong } else { look.hover }));
                }
                let ink = match i {
                    _ if on => Ink::of(look.on_accent),
                    Item::Move => muted,
                    Item::Draw if !s.can_draw => muted.alpha(0.45),
                    _ => text,
                };
                b.icon(p, x + (iw - icon) / 2.0, (h - icon) / 2.0, icon, ink);
                continue;
            }
            match i {
                Item::Size => {
                    if hot && s.kind == Kind::Area {
                        face(&mut b, Ink::of(if down { look.hover_strong } else { look.hover }));
                    }
                    let t = shorten(&d.texts.0, small, iw - 14.0 * zoom);
                    b.text_in(&t, (x + 7.0 * zoom, 0.0, iw - 14.0 * zoom, h), 0.5, small, true, text);
                }
                Item::Space => {
                    // What the button under the pointer does.
                    if let Some(name) = d.hover.and_then(|i| name(i, s)) {
                        b.text_in(&name, (x, 0.0, iw, h), 0.5, small, false, muted);
                    }
                }
                Item::Time => {
                    let r = 4.5 * zoom;
                    let cy = h / 2.0;
                    match d.state {
                        Some(State::Recording) => b.dot(x + 12.0 * zoom, cy, r, red),
                        Some(State::Paused) => b.ellipse(x + 12.0 * zoom - r, cy - r, r * 2.0, r * 2.0, 1.5 * zoom, muted),
                        _ => {}
                    }
                    b.text_in(&d.texts.0, (x + 23.0 * zoom, 0.0, iw, h), 0.0, small + 1, true, text);
                    b.text_in(&d.texts.1, (x + 23.0 * zoom, 0.0, iw - 25.0 * zoom, h), 1.0, small - 1, false, muted);
                }
                Item::Levels => {
                    let (y1, high) = (8.0 * zoom, h - 16.0 * zoom);
                    for (n, l) in d.levels.iter().enumerate() {
                        let bx = x + (5.0 + n as f32 * 7.0) * zoom;
                        b.round(bx, y1, 4.0 * zoom, high, 2.0 * zoom, Ink::of(look.track));
                        b.round(bx, y1 + high - *l as f32, 4.0 * zoom, *l as f32, 2.0 * zoom, Ink::of(look.success));
                    }
                }
                Item::Record | Item::Stop => {
                    let red = Ink(214, 48, 49, 1.0);
                    face(&mut b, if down { Ink(176, 36, 38, 1.0) } else if hot { Ink(228, 66, 66, 1.0) } else { red });
                    let (cx, cy, r) = (x + 15.0 * zoom, h / 2.0, 4.5 * zoom);
                    if i == Item::Record {
                        b.dot(cx, cy, r, Ink::WHITE);
                    } else {
                        b.round(cx - r, cy - r, r * 2.0, r * 2.0, 1.5 * zoom, Ink::WHITE);
                    }
                    let t = if i == Item::Record { "REC" } else { "Stop" };
                    b.text_in(t, (x + 25.0 * zoom, 0.0, iw - 28.0 * zoom, h), 0.4, small, true, Ink::WHITE);
                }
                _ => {}
            }
        }
    }

    fn hit(&self, (x, y): (i32, i32)) -> Option<Item> {
        if y < 0 || self.surface.as_ref().is_none_or(|s| y >= s.h) {
            return None;
        }
        self.items.iter().find(|(i, a, b)| x >= *a && x < *b && !matches!(i, Item::Space | Item::Levels | Item::Time)).map(|i| i.0)
    }

    fn click(&mut self, hwnd: HWND, i: Item) {
        let s = self.shown.lock().unwrap().clone();
        let tell = self.tell.clone();
        match i {
            Item::Pause => {
                if let Some(x) = &s.session {
                    x.pause();
                }
            }
            Item::Resume => {
                if let Some(x) = &s.session {
                    x.resume();
                }
            }
            Item::Stop => {
                if let Some(x) = &s.session {
                    x.stop();
                }
                tell(Command::Stop);
            }
            Item::Record => tell(Command::Record),
            Item::Shot => tell(Command::Shot),
            Item::Draw if s.can_draw => tell(Command::Draw),
            Item::Close => tell(Command::Close),
            Item::Pick => tell(Command::Pick),
            Item::Screen => tell(Command::Mode(Mode::Screen)),
            Item::Menu => {
                let list = [("Rectangle area", Mode::Area), ("Fullscreen", Mode::Screen), ("Specific window", Mode::Window), ("Around mouse", Mode::Mouse), ("Webcam", Mode::Webcam), ("Audio only", Mode::Sound)];
                let mut names: Vec<String> = list.iter().map(|l| l.0.to_owned()).collect();
                names.extend([String::new(), "Open the recorder".into()]);
                match self.menu(hwnd, &names, Item::Menu) {
                    Some(n) if n < list.len() => tell(Command::Mode(list[n].1)),
                    Some(_) => tell(Command::Window),
                    None => {}
                }
            }
            Item::Size if s.kind == Kind::Area => {
                let m = {
                    let (x, y) = s.area.center();
                    screen::screen_at(&screen::monitors(), x, y).map_or(s.area, |m| m.rect())
                };
                let mut names = Vec::new();
                let mut to = Vec::new();
                for (w, h) in screen::SIZES {
                    if w <= m.w && h <= m.h {
                        names.push(format!("{w} × {h}{}", if w < h { "  (tall)" } else { "" }));
                        to.push(Region { x: s.area.center().0 - w / 2, y: s.area.center().1 - h / 2, w, h });
                    }
                }
                for (n, r) in s.recent.iter().enumerate() {
                    if n == 0 {
                        names.push(String::new());
                        to.push(*r);
                    }
                    names.push(format!("Used before: {} × {} at {}, {}", r.w, r.h, r.x, r.y));
                    to.push(*r);
                }
                names.push(String::new());
                to.push(s.area);
                for (n, (a, b)) in [("16:9", (16, 9)), ("4:3", (4, 3)), ("1:1", (1, 1)), ("9:16", (9, 16))] {
                    names.push(format!("Make it {n}"));
                    to.push(fit(s.area, a, b, m));
                }
                if let Some(r) = self.menu(hwnd, &names, Item::Size).and_then(|n| to.get(n)) {
                    let r = screen::normalize(r.moved_into(m), screen::desktop());
                    moved(&self.shown, r);
                    tell(Command::Area(r));
                }
            }
            _ => {}
        }
        self.refresh(hwnd);
    }

    /// Windows' own menu under a button: which was chosen (an empty name is a line).
    fn menu(&self, hwnd: HWND, names: &[String], under: Item) -> Option<usize> {
        let x = self.items.iter().find(|i| i.0 == under).map_or(0, |i| i.1);
        unsafe {
            let m = CreatePopupMenu();
            for (i, n) in names.iter().enumerate() {
                if n.is_empty() {
                    AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
                } else {
                    AppendMenuW(m, MF_STRING, i + 1, crate::win::wide(n.replace('&', "&&")).as_ptr());
                }
            }
            SetForegroundWindow(hwnd);
            let y = self.at.1 + self.surface.as_ref().map_or(0, |s| s.h);
            let n = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, self.at.0 + x, y, 0, hwnd, std::ptr::null());
            DestroyMenu(m);
            (n as usize).checked_sub(1)
        }
    }
}

/// How much of a level's bar is filled: quiet talk already shows.
fn meter(l: f32) -> f32 {
    let db = 20.0 * l.max(1e-5).log10();
    ((db + 50.0) / 50.0).clamp(0.0, 1.0)
}

fn shorten(s: &str, size: i32, w: f32) -> String {
    if paint::text(s, size, true).w as f32 <= w {
        return s.to_owned();
    }
    let all: Vec<char> = s.chars().collect();
    (1..all.len()).rev().map(|n| all[..n].iter().collect::<String>().trim_end().to_owned() + "…").find(|t| paint::text(t, size, true).w as f32 <= w).unwrap_or_default()
}

fn name(i: Item, s: &Shown) -> Option<String> {
    Some(match i {
        Item::Menu => "What to record".into(),
        Item::Screen => "Fullscreen".into(),
        Item::Pick => "Choose an area".into(),
        Item::Size if s.kind == Kind::Area => "Sizes".into(),
        Item::Record | Item::Stop => s.key.clone(),
        Item::Pause => "Pause".into(),
        Item::Resume => "Go on".into(),
        Item::Shot => "Screenshot".into(),
        Item::Draw if s.can_draw => "Draw".into(),
        Item::Draw => "Not on a window".into(),
        Item::Move => "Drag to move".into(),
        Item::Close => "Close".into(),
        _ => return None,
    })
}

/// The largest `a`:`b` area in the middle of `r`, at least as large as its smaller side.
fn fit(r: Region, a: i32, b: i32, m: Region) -> Region {
    let (w, h) = if r.w * b > r.h * a { (r.h * a / b, r.h) } else { (r.w, r.w * b / a) };
    let (cx, cy) = r.center();
    screen::normalize(Region { x: cx - w / 2, y: cy - h / 2, w, h }, m)
}

impl Handler for Bar {
    fn on(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            TOLD => self.refresh(hwnd),
            WM_TIMER => {
                if w == 1 {
                    self.refresh(hwnd);
                }
            }
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as LRESULT),
            WM_SETCURSOR => {
                layer::cursor(if self.hover == Some(Item::Move) || self.drag.is_some() { IDC_SIZEALL } else { IDC_ARROW });
                return Some(1);
            }
            WM_MOUSEMOVE => {
                if let Some((from, r)) = self.drag {
                    let (x, y) = screen::pointer();
                    moved(&self.shown, drag_area(r, WHOLE, (x - from.0, y - from.1), screen::desktop()));
                } else {
                    self.hover = self.hit(layer::point(l));
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe { TrackMouseEvent(&mut t) };
                }
                self.refresh(hwnd);
            }
            // WM_MOUSELEAVE
            0x02A3 => {
                self.hover = None;
                self.refresh(hwnd);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let i = self.hit(layer::point(l));
                unsafe { SetCapture(hwnd) };
                let s = self.shown.lock().unwrap();
                let (own, area) = (s.kind == Kind::Area, s.area);
                drop(s);
                // The empty places move it too.
                if matches!(i, None | Some(Item::Move)) {
                    if own {
                        self.drag = Some((screen::pointer(), area));
                    }
                } else {
                    self.down = i;
                }
                self.refresh(hwnd);
            }
            WM_LBUTTONUP => {
                let down = self.down.take();
                let dragged = self.drag.take().is_some();
                unsafe { ReleaseCapture() };
                if dragged {
                    (self.tell)(Command::Area(self.shown.lock().unwrap().area));
                }
                if let Some(i) = down.filter(|i| self.hit(layer::point(l)) == Some(*i)) {
                    self.click(hwnd, i);
                }
                self.refresh(hwnd);
            }
            WM_CAPTURECHANGED => {
                self.down = None;
                self.drag = None;
            }
            _ => return None,
        }
        Some(0)
    }
}

// ---- The count before a recording ------------------------------------------------------------

/// "3, 2, 1" in the middle of what is recorded.
pub struct Count {
    rx: mpsc::Receiver<()>,
    _thread: layer::Thread,
}

struct Counting {
    at: (i32, i32),
    from: std::time::Instant,
    secs: u32,
    last: u32,
    zoom: f32,
    tell: Box<dyn Fn()>,
}

impl Count {
    pub fn start(area: Region, secs: u32, wake: impl Fn() + Send + 'static) -> Count {
        let (tx, rx) = mpsc::channel();
        let thread = layer::Thread::start("recorder count", move || {
            let at = area.center();
            let c = Counting { at, from: std::time::Instant::now(), secs, last: 0, zoom: paint::zoom_at(at.0, at.1), tell: Box::new(move || {
                let _ = tx.send(());
                wake();
            }) };
            let h = layer::window(WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, Rc::new(RefCell::new(c)));
            paint::hide_from_capture(h);
            unsafe {
                PostMessageW(h, WM_TIMER, 1, 0);
                SetTimer(h, 1, 30, None);
            }
        });
        Count { rx, _thread: thread }
    }

    pub fn done(&self) -> bool {
        self.rx.try_recv().is_ok()
    }
}

impl Handler for Counting {
    fn on(&mut self, hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
        if msg != WM_TIMER {
            return None;
        }
        let left = self.secs.saturating_sub(self.from.elapsed().as_secs() as u32);
        if left == 0 {
            unsafe {
                KillTimer(hwnd, 1);
                ShowWindow(hwnd, SW_HIDE);
            }
            (self.tell)();
        } else if left != self.last {
            self.last = left;
            let size = (132.0 * self.zoom) as i32;
            if let Some(mut s) = Surface::new(size, size) {
                let mut b = s.brush();
                let k = size as f32;
                b.wipe();
                b.dot(k / 2.0, k / 2.0, k / 2.0 - 1.0, Ink(18, 18, 20, 0.82));
                b.text_in(&left.to_string(), (0.0, -k * 0.03, k, k), 0.5, size / 2, true, Ink::WHITE);
                s.show(hwnd, self.at.0 - size / 2, self.at.1 - size / 2, 1.0);
                unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Region = Region { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn sides_are_dragged_and_stay_even_and_on_the_screen() {
        let r = Region { x: 100, y: 100, w: 640, h: 480 };
        assert_eq!(drag_area(r, WHOLE, (-500, 5000), HD), Region { x: 0, y: 600, w: 640, h: 480 });
        assert_eq!(drag_area(r, [false, false, true, true], (33, 21), HD), Region { x: 100, y: 100, w: 672, h: 500 });
        // The far side stays where it is, however far the near one is dragged.
        let l = drag_area(r, [true, true, false, false], (5000, 5000), HD);
        assert_eq!((l.x + l.w, l.y + l.h, l.w, l.h), (740, 580, 64, 64));
        let l = drag_area(r, [true, true, false, false], (-33, -21), HD);
        assert_eq!((l.x + l.w, l.y + l.h, l.w % 2, l.h % 2), (740, 580, 0, 0));
        assert_eq!(drag_area(r, [false, false, true, true], (9000, 9000), HD), Region { x: 100, y: 100, w: 1820, h: 980 });
    }

    #[test]
    fn the_bar_is_beside_the_area_and_on_the_screen() {
        let size = (500, 38);
        let at = |r| bar_place(Kind::Area, r, size, HD);
        assert_eq!(at(Region { x: 600, y: 300, w: 700, h: 400 }), (700, 254));
        // No room above: below. None at all: in it.
        assert_eq!(at(Region { x: 600, y: 10, w: 700, h: 400 }).1, 418);
        assert_eq!(at(HD).1, 4);
        // Small and at the edge: not past it.
        assert_eq!(at(Region { x: 0, y: 300, w: 100, h: 100 }).0, 0);
        assert_eq!(at(Region { x: 1820, y: 300, w: 100, h: 100 }).0, 1420);
        assert_eq!(bar_place(Kind::Bar, HD, size, HD), (710, 0));
    }

    #[test]
    fn a_shape_is_fitted_in_the_area() {
        let f = fit(Region { x: 100, y: 100, w: 800, h: 800 }, 16, 9, HD);
        assert_eq!((f.w, f.h, f.x), (800, 450, 100));
        let f = fit(Region { x: 100, y: 100, w: 800, h: 640 }, 9, 16, HD);
        assert_eq!((f.w, f.h), (360, 640));
    }
}
