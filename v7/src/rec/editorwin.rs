//! The media editor's window (Tasks → Media editor...): open a video or a sound file, play it,
//! cut it into clips on a timeline and select, move, trim or remove them; crop with a box drawn
//! on the picture, flip, rotate, colour, speed up, resize, change the volume and fade; then
//! export (ffmpeg).
//!
//! It works as video editors do: Space plays and pauses, C is the cut tool (a click cuts the clip
//! there) and V the selection tool, Delete removes the selected clips (Shift+Delete also closes
//! the space), and Ctrl+Z / Ctrl+Y undo and redo. Snap pulls a dragged clip, edge or cut onto the
//! playhead, the marks and other clips' edges; the magnetic timeline keeps every clip end to end.
//! Nothing a key does is animated: an editor's keys are pressed hundreds of times an hour.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use egui::{Color32, CursorIcon, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use super::editor::{self, CROP_PRESETS, Crop, Edit, MediaInfo, QUALITIES, RESOLUTIONS, ROTATIONS};
use super::player::{self, Player};
use super::timeline::{Edge, History, Timeline, snap};
use crate::dialogs::{Outcome, sizable_window};
use crate::icons::Icon;
use crate::motion;
use crate::winui::{self, ButtonKind, r};

const START: [f32; 2] = [1180.0, 760.0];
const LEAST: [f32; 2] = [960.0, 700.0];
/// The settings column on the right.
const SIDE: f32 = 284.0;
/// The timeline block: its toolbar, ruler, track and scroll bar.
const TL_H: f32 = 150.0;
/// How near (in points) a drag must come to a snap point to be pulled onto it.
const SNAP_PX: f32 = 8.0;
/// How near (in points) to a clip's edge a press trims instead of moving.
const EDGE_PX: f32 = 6.0;

struct Export {
    done: Arc<AtomicU64>, // seconds × 1000
    total: f64,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<PathBuf, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Blade,
}

/// What undo puts back.
#[derive(Clone, PartialEq)]
struct State {
    tl: Timeline,
    marks: (Option<f64>, Option<f64>),
}

/// A crop handle: which sides it moves (-1 left/top, 1 right/bottom, 0 neither); (0, 0) is the
/// whole box.
type Handle = (i8, i8);

enum Drag {
    Move { before: State, base: Timeline, ids: Vec<u64>, grab: f64 },
    Trim { before: State, base: Timeline, id: u64, edge: Edge, grab: f64 },
    Band { from: Pos2, keep: Vec<u64> },
    Scrub { resume: bool },
    Scroll { grab: f32, base: f64 },
    Crop { handle: Handle, base: Crop, grab: Pos2 },
}

enum Hit {
    Edge(u64, Edge),
    Body(u64),
    Empty,
}

pub struct MediaEditor {
    ffmpeg: Option<PathBuf>,
    file: Option<PathBuf>,
    info: Option<MediaInfo>,
    edit: Option<Edit>,
    tl: Option<Timeline>,
    mark_in: Option<f64>,
    mark_out: Option<f64>,
    selected: Vec<u64>,
    tool: Tool,
    snapping: bool,
    magnetic: bool,
    /// Points per second; `None` fits the whole timeline in view.
    zoom: Option<f64>,
    /// The timeline's second at the track's left edge.
    scroll: f64,
    /// The track's width last drawn (for zooming from a key).
    track_width: f32,
    /// The scale when the drag began.
    held_pps: Option<f64>,
    history: History<State>,
    player: Option<Player>,
    drag: Option<Drag>,
    /// Where a drag was pulled onto, to show it.
    snapped: Option<f64>,
    crop_edit: bool,
    /// The playhead, in timeline seconds.
    position: f64,
    texture: Option<egui::TextureHandle>,
    shown_key: String,
    /// The size frames are made at (the picture's place, in pixels).
    fit: (u32, u32),
    frame: Option<mpsc::Receiver<Result<Vec<u8>, String>>>,
    picking: Option<mpsc::Receiver<Option<PathBuf>>>,
    export: Option<Export>,
    status: String,
    open: Option<&'static str>,
    format: String,
}

fn ffmpeg() -> Option<PathBuf> {
    crate::engine::tools::ffmpeg_here()
}

impl MediaEditor {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut me = MediaEditor {
            ffmpeg: ffmpeg(),
            file: None,
            info: None,
            edit: None,
            tl: None,
            mark_in: None,
            mark_out: None,
            selected: Vec::new(),
            tool: Tool::Select,
            snapping: true,
            magnetic: true,
            zoom: None,
            scroll: 0.0,
            track_width: 800.0,
            held_pps: None,
            history: History::default(),
            player: None,
            drag: None,
            snapped: None,
            crop_edit: false,
            position: 0.0,
            texture: None,
            shown_key: String::new(),
            fit: (640, 360),
            frame: None,
            picking: None,
            export: None,
            status: crate::i18n::t("Open a video or a sound file").to_owned(),
            open: None,
            format: "mp4".into(),
        };
        if let Some(f) = file {
            me.load(f);
        }
        me
    }

    pub fn busy(&self) -> bool {
        self.export.is_some()
    }

    /// Edit another file; not in place of one that has been changed here.
    pub fn open_file(&mut self, file: PathBuf) {
        if self.busy() || self.file.is_some() && self.history.can_undo() {
            self.status = "Finish or close this edit first, then open the other recording".into();
        } else {
            self.load(file);
        }
    }

    fn load(&mut self, file: PathBuf) {
        let Some(ff) = self.ffmpeg.clone() else {
            self.status = crate::i18n::t("ffmpeg is needed to edit: install it in Options → Helpers").to_owned();
            return;
        };
        match editor::probe(&ff, &file) {
            Ok(info) => {
                self.player = None;
                self.edit = Some(Edit::new(&info));
                self.tl = Some(Timeline::new(info.duration));
                self.info = Some(info);
                self.format = if info.has_video { "mp4".into() } else { "mp3".into() };
                self.file = Some(file);
                self.mark_in = None;
                self.mark_out = None;
                self.selected.clear();
                self.history.clear();
                self.zoom = None;
                self.scroll = 0.0;
                self.crop_edit = false;
                self.position = 0.0;
                self.shown_key.clear();
                self.texture = None;
                self.status = String::new();
            }
            Err(e) => self.status = e,
        }
    }

    // ---- The timeline's state, undo and playback ----

    fn state(&self) -> Option<State> {
        Some(State { tl: self.tl.clone()?, marks: (self.mark_in, self.mark_out) })
    }

    fn restore(&mut self, s: State) {
        self.tl = Some(s.tl);
        (self.mark_in, self.mark_out) = s.marks;
        let tl = self.tl.as_ref().unwrap();
        self.selected.retain(|id| tl.index(*id).is_some());
        self.position = self.position.min(tl.end());
        self.after_edit();
    }

    /// Keep `before` for undo; playback goes on from where it is, over the new timeline.
    fn commit(&mut self, before: State) {
        if let Some(now) = self.state() {
            self.history.record(before, &now);
        }
        self.after_edit();
    }

    fn after_edit(&mut self) {
        self.shown_key.clear();
        if self.player.is_some() {
            self.play_from(self.position);
        }
    }

    /// An edit to the timeline, undoable.
    fn change(&mut self, f: impl FnOnce(&mut Self)) {
        let Some(before) = self.state() else { return };
        f(self);
        self.commit(before);
    }

    fn end(&self) -> f64 {
        self.tl.as_ref().map_or(0.0, Timeline::end)
    }

    fn frame_step(&self) -> f64 {
        self.info.map_or(0.04, |i| if i.fps > 0.0 { 1.0 / i.fps } else { 0.04 })
    }

    fn toggle_play(&mut self) {
        if let Some(p) = self.player.take() {
            self.position = p.now();
            self.shown_key.clear();
            return;
        }
        let to = self.mark_out.filter(|o| *o > self.position + 0.01).unwrap_or(self.end());
        if self.position >= to - 0.01 {
            self.position = self.mark_in.unwrap_or(0.0);
        }
        self.crop_edit = false;
        self.play_from(self.position);
    }

    fn play_from(&mut self, from: f64) {
        let (Some(ff), Some(file), Some(info), Some(edit), Some(tl)) =
            (self.ffmpeg.clone(), self.file.clone(), self.info, self.edit.as_ref(), self.tl.as_ref())
        else {
            return;
        };
        let to = self.mark_out.filter(|o| *o > from + 0.01).unwrap_or(tl.end());
        if to - from < 0.01 {
            self.player = None;
            return;
        }
        let video = if info.has_video {
            match editor::preview_filters(&info, edit, self.fit, false) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        } else {
            None
        };
        let fps = if info.fps > 0.0 { info.fps.min(30.0) } else { 30.0 };
        self.player = Some(Player::start(player::Request {
            ffmpeg: ff,
            file,
            segments: player::segments(tl, from, to),
            from,
            to,
            video,
            fps,
            audio: info.has_audio && !(edit.mute && info.has_video),
            gain: if edit.mute { 0.0 } else { edit.volume_percent / 100.0 },
        }));
    }

    fn seek(&mut self, t: f64) {
        self.position = t.clamp(0.0, self.end().max(0.0));
        if self.player.is_some() {
            self.play_from(self.position);
        }
    }

    fn split_at(&mut self, t: f64) {
        self.change(|me| {
            if let Some(tl) = &mut me.tl {
                tl.split(t);
            }
        });
    }

    fn delete_selected(&mut self, ripple: bool) {
        if self.selected.is_empty() {
            return;
        }
        let (ids, magnetic) = (std::mem::take(&mut self.selected), self.magnetic);
        self.change(|me| {
            if let Some(tl) = &mut me.tl {
                tl.delete(&ids, ripple, magnetic);
            }
        });
    }

    fn set_magnetic(&mut self, on: bool) {
        self.magnetic = on;
        if on {
            self.change(|me| {
                if let Some(tl) = &mut me.tl {
                    tl.close_gaps();
                }
            });
        }
    }

    /// The points a drag snaps onto: the playhead, the marks and every edit point but `skip`'s.
    fn snap_targets(&self, skip: &[u64]) -> Vec<f64> {
        let mut v = vec![0.0, self.position];
        v.extend(self.mark_in);
        v.extend(self.mark_out);
        if let Some(tl) = &self.tl {
            for c in tl.clips.iter().filter(|c| !skip.contains(&c.id)) {
                v.push(c.at);
                v.push(c.end());
            }
        }
        v
    }

    // ---- Frames ----

    fn refresh_frame(&mut self) {
        if self.player.is_some() {
            return;
        }
        let (Some(ff), Some(file), Some(info), Some(edit), Some(tl)) =
            (self.ffmpeg.clone(), self.file.clone(), self.info, self.edit.as_ref(), self.tl.as_ref())
        else {
            return;
        };
        if !info.has_video || self.frame.is_some() {
            return;
        }
        let Some(src) = tl.source_time(self.position) else {
            self.shown_key = "gap".into();
            return;
        };
        let filters = match editor::preview_filters(&info, edit, self.fit, self.crop_edit) {
            Ok((f, _)) => f,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let key = format!("{src:.3}|{}", filters.join(","));
        if key == self.shown_key {
            return;
        }
        self.shown_key = key;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(editor::preview_frame(&ff, &file, src, &filters));
        });
        self.frame = Some(rx);
    }

    fn show_rgba(&mut self, ctx: &egui::Context, size: [usize; 2], rgba: &[u8]) {
        let ci = egui::ColorImage::from_rgba_unmultiplied(size, rgba);
        match &mut self.texture {
            Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("media-editor-frame", ci, egui::TextureOptions::LINEAR)),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.picking
            && let Ok(file) = rx.try_recv()
        {
            self.picking = None;
            if let Some(f) = file {
                self.load(f);
            }
        }
        if let Some(rx) = &self.frame
            && let Ok(result) = rx.try_recv()
        {
            self.frame = None;
            match result.and_then(|png| image::load_from_memory(&png).map_err(|e| e.to_string())) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    if self.player.is_none() {
                        self.show_rgba(ctx, size, rgba.as_raw());
                    }
                }
                Err(e) => self.status = e,
            }
        }
        if let Some(p) = &mut self.player {
            let now = p.now();
            let size = p.size;
            let frame = p.frame(now);
            let done = p.finished();
            self.position = now;
            if let Some(f) = frame {
                self.show_rgba(ctx, [size.0 as usize, size.1 as usize], &f.rgba);
                // The still frame for here is now on screen.
                self.shown_key.clear();
            }
            if done {
                self.player = None;
            }
            ctx.request_repaint();
        }
        if let Some(x) = &self.export
            && let Ok(result) = x.result.try_recv()
        {
            self.export = None;
            self.status = match result {
                Ok(file) => crate::i18n::fmt(crate::i18n::t("Saved: {file}"), &[("file", &file.display().to_string())]),
                Err(e) => e,
            };
        }
    }

    // ---- Export ----

    fn start_export(&mut self) {
        let (Some(ff), Some(file), Some(info), Some(mut edit), Some(tl)) =
            (self.ffmpeg.clone(), self.file.clone(), self.info, self.edit.clone(), self.tl.as_ref())
        else {
            return;
        };
        let range = self.range();
        edit.start = 0.0;
        edit.end = info.duration;
        edit.pieces = if tl.is_untouched() && range.is_none() { None } else { Some(tl.pieces(range)) };
        let out = editor::export_path(&file, &self.format);
        let (cmd, total) = match editor::export_command(&ff, &file, &out, &info, &edit) {
            Ok(c) => c,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (d, c) = (done.clone(), cancel.clone());
        std::thread::spawn(move || {
            let mut command = Command::new(&cmd[0]);
            command.args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000);
            }
            let mut child = match command.spawn() {
                Ok(ch) => ch,
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
            };
            let err = child.stderr.take();
            let err_text = std::thread::spawn(move || {
                let mut s = String::new();
                if let Some(e) = err {
                    for l in BufReader::new(e).lines().map_while(Result::ok) {
                        s = l;
                    }
                }
                s
            });
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if c.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        break;
                    }
                    if let Some(s) = editor::progress_seconds(&line) {
                        d.store((s * 1000.0) as u64, Ordering::Relaxed);
                    }
                }
            }
            let status = child.wait();
            let last = err_text.join().unwrap_or_default();
            let _ = tx.send(if c.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&out);
                Err(crate::i18n::t("Export cancelled").to_owned())
            } else if status.is_ok_and(|s| s.success()) {
                Ok(out)
            } else {
                let _ = std::fs::remove_file(&out);
                Err(format!("{}: {last}", crate::i18n::t("Export failed")))
            });
        });
        self.export = Some(Export { done, total, cancel, result: rx });
        self.status = crate::i18n::t("Exporting…").to_owned();
    }

    /// The in and out marks, as a range of the timeline (either alone runs to the end).
    fn range(&self) -> Option<(f64, f64)> {
        if self.mark_in.is_none() && self.mark_out.is_none() {
            return None;
        }
        let a = self.mark_in.unwrap_or(0.0);
        let b = self.mark_out.unwrap_or(self.end());
        (b > a).then_some((a, b))
    }

    /// What the export will last.
    fn kept(&self) -> f64 {
        let Some(tl) = &self.tl else { return 0.0 };
        let len: f64 = tl.pieces(self.range()).iter().map(|p| p.end - p.start).sum();
        len / self.edit.as_ref().map_or(1.0, |e| e.speed.max(0.01))
    }

    // ---- Keys ----

    /// The editor's keys, read before any control is drawn so a focused button or slider never
    /// takes Space or an arrow.
    fn keys(&mut self, ui: &mut egui::Ui) {
        if self.tl.is_none() || self.drag.is_some() {
            return;
        }
        let step = self.frame_step();
        let ctrl = Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        let none = Modifiers::NONE;
        let mut pressed: Vec<&'static str> = Vec::new();
        ui.input_mut(|i| {
            // Longer shortcuts first: Shift+Delete before Delete, Ctrl+Shift+Z before Ctrl+Z.
            let keys: [(&'static str, Modifiers, Key); 31] = [
                ("redo", ctrl | shift, Key::Z),
                ("undo", ctrl, Key::Z),
                ("redo", ctrl, Key::Y),
                ("split", ctrl, Key::K),
                ("all", ctrl, Key::A),
                ("ripple", shift, Key::Delete),
                ("ripple", shift, Key::Backspace),
                ("lift", none, Key::Delete),
                ("lift", none, Key::Backspace),
                ("back1s", shift, Key::ArrowLeft),
                ("fwd1s", shift, Key::ArrowRight),
                ("back", none, Key::ArrowLeft),
                ("fwd", none, Key::ArrowRight),
                ("prev", none, Key::ArrowUp),
                ("next", none, Key::ArrowDown),
                ("home", none, Key::Home),
                ("end", none, Key::End),
                ("unmark", Modifiers::ALT, Key::X),
                ("in", none, Key::I),
                ("out", none, Key::O),
                ("blade", none, Key::C),
                ("blade", none, Key::B),
                ("select", none, Key::V),
                ("select", none, Key::A),
                ("snap", none, Key::S),
                ("snap", none, Key::N),
                ("zin", none, Key::Equals),
                ("zin", none, Key::Plus),
                ("zout", none, Key::Minus),
                ("fit", none, Key::Backslash),
                ("play", none, Key::Space),
            ];
            for (name, m, k) in keys {
                if i.consume_key(m, k) {
                    pressed.push(name);
                }
            }
            // Windows' Shift+Delete arrives as Cut (and Ctrl+X too): with Shift, it is the ripple delete.
            let cut = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
            if cut && i.modifiers.shift {
                i.events.retain(|e| !matches!(e, egui::Event::Cut));
                pressed.push("ripple");
            }
            if i.consume_key(none, Key::Escape) {
                pressed.push("escape");
            }
            if self.crop_edit && i.consume_key(none, Key::Enter) {
                pressed.push("escape");
            }
        });
        for name in pressed {
            match name {
                "play" => self.toggle_play(),
                "undo" => {
                    if let Some(now) = self.state()
                        && let Some(s) = self.history.undo(&now)
                    {
                        self.restore(s);
                    }
                }
                "redo" => {
                    if let Some(now) = self.state()
                        && let Some(s) = self.history.redo(&now)
                    {
                        self.restore(s);
                    }
                }
                "split" => self.split_at(self.position),
                "all" => self.selected = self.tl.as_ref().map_or(vec![], |t| t.clips.iter().map(|c| c.id).collect()),
                "ripple" => self.delete_selected(true),
                "lift" => self.delete_selected(false),
                "back" => self.seek(self.position - step),
                "fwd" => self.seek(self.position + step),
                "back1s" => self.seek(self.position - 1.0),
                "fwd1s" => self.seek(self.position + 1.0),
                "prev" | "next" => {
                    let mut points = self.tl.as_ref().map_or(vec![], Timeline::edit_points);
                    points.extend(self.mark_in);
                    points.extend(self.mark_out);
                    let at = self.position;
                    let to = if name == "prev" {
                        points.into_iter().filter(|p| *p < at - 1e-4).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p))))
                    } else {
                        points.into_iter().filter(|p| *p > at + 1e-4).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.min(p))))
                    };
                    if let Some(t) = to {
                        self.seek(t);
                    }
                }
                "home" => self.seek(0.0),
                "end" => self.seek(self.end()),
                "in" => {
                    let t = self.position;
                    self.change(|me| {
                        me.mark_in = Some(t);
                        if me.mark_out.is_some_and(|o| o <= t) {
                            me.mark_out = None;
                        }
                    });
                }
                "out" => {
                    let t = self.position;
                    self.change(|me| {
                        me.mark_out = Some(t);
                        if me.mark_in.is_some_and(|i| i >= t) {
                            me.mark_in = None;
                        }
                    });
                }
                "unmark" => self.change(|me| {
                    me.mark_in = None;
                    me.mark_out = None;
                }),
                "blade" => self.tool = Tool::Blade,
                "select" => self.tool = Tool::Select,
                "snap" => self.snapping = !self.snapping,
                "zin" => self.zoom_by(1.5, None),
                "zout" => self.zoom_by(1.0 / 1.5, None),
                "fit" => self.zoom = None,
                "escape" => {
                    if self.crop_edit {
                        self.crop_edit = false;
                        self.shown_key.clear();
                    } else if self.tool == Tool::Blade {
                        self.tool = Tool::Select;
                    } else {
                        self.selected.clear();
                    }
                }
                _ => {}
            }
        }
    }

    // ---- The timeline's view ----

    /// Points per second now, for a track `width` wide.
    fn pps(&self, width: f32) -> f64 {
        // Held while a clip or an edge is dragged: in "fit" the scale would follow the length
        // changing under the pointer.
        if let Some(held) = self.held_pps
            && self.drag.is_some()
        {
            return held;
        }
        let fit = width as f64 / (self.end().max(0.5) * 1.02);
        self.zoom.unwrap_or(fit).clamp(fit.min(1.0), 2000.0)
    }

    /// Zoom by `factor`, keeping timeline time `around` (the playhead if `None`) where it is.
    fn zoom_by(&mut self, factor: f64, around: Option<(f64, f32)>) {
        let w = self.track_width.max(100.0);
        let now = self.pps(w);
        let new = (now * factor).clamp(w as f64 / (self.end().max(0.5) * 1.02), 2000.0);
        let (t, x) = around.unwrap_or((self.position, ((self.position - self.scroll) * now) as f32));
        self.zoom = Some(new);
        self.scroll = (t - x as f64 / new).max(0.0);
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<()> {
        self.poll(ctx);
        self.refresh_frame();
        if self.export.is_some() || self.frame.is_some() || self.picking.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let out = sizable_window(ctx, "media-editor", "Media editor", START, LEAST, winui::BG(), |ui, o, size| self.body(ui, o, size));
        if !out.is_open() {
            self.player = None;
        }
        out
    }

    fn combo(&mut self, ui: &mut egui::Ui, id: &'static str, rc: Rect, shown: &str, items: &[String], enabled: bool) -> Option<usize> {
        super::dropdown(ui, id, rc, shown, items, enabled)
    }

    fn slider(ui: &mut egui::Ui, rc: Rect, value: &mut f32, range: std::ops::RangeInclusive<f32>, enabled: bool) -> bool {
        ui.add_enabled_ui(enabled, |ui| {
            // As wide as its place, with room for the figure.
            ui.spacing_mut().slider_width = (rc.width() - 58.0).max(40.0);
            ui.put(rc, egui::Slider::new(value, range).trailing_fill(true).show_value(true)).changed()
        })
        .inner
    }

    fn body(&mut self, ui: &mut egui::Ui, o: Pos2, size: egui::Vec2) -> Outcome<()> {
        let (w, h) = (size.x, size.y);
        self.keys(ui);
        let p = ui.painter().clone();
        let t = crate::i18n::t;
        let idle = self.export.is_none();

        // Open: in the middle while there is nothing to edit yet, then out of the way.
        let empty = self.info.is_none();
        let (at, kind) = if empty {
            let all = r(o, 16.0, 16.0, w - 32.0, h - 64.0);
            p.rect_filled(all, winui::PANEL, winui::FIELD());
            p.rect_stroke(all, winui::PANEL, Stroke::new(1.0_f32, winui::pal().border_soft), StrokeKind::Inside);
            let c = all.center();
            Icon::MediaEditor.image(true).paint_at(ui, Rect::from_center_size(c - vec2(0.0, 62.0), vec2(48.0, 48.0)));
            let line = if self.status.is_empty() { t("Open a video or a sound file") } else { &self.status };
            p.text(c - vec2(0.0, 16.0), egui::Align2::CENTER_CENTER, winui::shorten(&p, line, all.width() - 40.0), winui::font(), winui::TEXT());
            p.text(c + vec2(0.0, 4.0), egui::Align2::CENTER_CENTER, t("Play it, cut it into clips, move and trim them, crop, then save a copy."), winui::font(), winui::MUTED());
            (Rect::from_center_size(c + vec2(0.0, 38.0), vec2(120.0, 28.0)), ButtonKind::Default)
        } else {
            (r(o, 16.0, 12.0, 100.0, 24.0), ButtonKind::Normal)
        };
        if winui::button(ui, at, "Open...", kind, false, None).clicked() && idle && self.picking.is_none() {
            let (tx, rx) = mpsc::channel();
            let title = t("Open a video or a sound file").to_owned();
            std::thread::spawn(move || {
                let _ = tx.send(
                    crate::winui::file_dialog(&title)
                        .add_filter("Media", &["mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "flv", "mp3", "m4a", "wav", "aac", "ogg", "opus", "flac"])
                        .add_filter("All files", &["*"])
                        .pick_file(),
                );
            });
            self.picking = Some(rx);
        }
        let name = self.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let about = self.info.map_or(String::new(), |i| {
            if i.has_video {
                format!("{name}   {}×{}  {:.0} fps  {}", i.width, i.height, i.fps, editor::format_time(i.duration))
            } else {
                format!("{name}   {}", editor::format_time(i.duration))
            }
        });
        winui::fit(ui, &p, o.x + 126.0, o.y + 28.0, &about, winui::TEXT(), o.x + w - 16.0, ("ed-about", 0));

        if empty {
            return self.close(ui, o, w, h);
        }
        let Some(info) = self.info else { return self.close(ui, o, w, h) };

        // Where everything goes.
        let tl_top = h - 48.0 - TL_H;
        let transport_y = tl_top - 40.0;
        let view = r(o, 16.0, 46.0, w - 32.0 - SIDE - 12.0, transport_y - 54.0);
        let ppp = ui.ctx().pixels_per_point();
        let fit = (((view.width() * ppp) as u32 / 16 * 16).clamp(160, 1280), ((view.height() * ppp) as u32 / 16 * 16).clamp(90, 720));
        if fit != self.fit && self.drag.is_none() {
            self.fit = fit;
        }

        self.picture(ui, &p, view, &info);
        self.transport(ui, &p, o, view, transport_y);
        self.settings(ui, &p, o, w, idle, &info);
        self.timeline(ui, &p, o, w, tl_top);

        // Export, its progress, and saving the frame.
        let by = h - 36.0;
        if let Some(x) = &self.export {
            let done = x.done.load(Ordering::Relaxed) as f64 / 1000.0;
            let frac = (done / x.total.max(0.001)).clamp(0.0, 1.0) as f32;
            winui::progress_bar(&p, r(o, 16.0, by + 4.0, w - 360.0, 16.0), Some(frac), ui.input(|i| i.time));
            if winui::button(ui, r(o, w - 196.0, by, 100.0, 24.0), "Cancel", ButtonKind::Normal, false, None).clicked() {
                x.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            if winui::button(ui, r(o, w - 196.0, by, 100.0, 24.0), "Export", ButtonKind::Default, false, None).clicked() {
                self.start_export();
            }
            if info.has_video
                && winui::button(ui, r(o, w - 316.0, by, 114.0, 24.0), "Save frame...", ButtonKind::Normal, false, None).clicked()
                && let (Some(ff), Some(file), Some(e), Some(src)) =
                    (self.ffmpeg.clone(), self.file.clone(), self.edit.clone(), self.tl.as_ref().and_then(|tl| tl.source_time(self.position)))
                && let Ok(filters) = editor::video_filters(&info, &e, None)
            {
                let out = editor::export_path(&file, "png");
                let cmd = editor::frame_export_command(&ff, &file, &out, src, &filters);
                let mut c = Command::new(&cmd[0]);
                c.args(&cmd[1..]);
                {
                    use std::os::windows::process::CommandExt;
                    c.creation_flags(0x0800_0000);
                }
                self.status = match c.status() {
                    Ok(s) if s.success() => crate::i18n::fmt(t("Saved: {file}"), &[("file", &out.display().to_string())]),
                    _ => t("The frame couldn't be saved").to_owned(),
                };
            }
            let line = if self.status.is_empty() {
                t("Space play · C cut · V select · Delete remove · Shift+Delete close the gap · I / O marks · Ctrl+Z undo")
            } else {
                &self.status
            };
            winui::fit(ui, &p, o.x + 16.0, o.y + by + 17.0, line, winui::MUTED(), o.x + w - 330.0, ("ed-status", 0));
        }
        self.close(ui, o, w, h)
    }

    // ---- The picture, and the crop box on it ----

    fn picture(&mut self, ui: &mut egui::Ui, p: &egui::Painter, view: Rect, info: &MediaInfo) {
        p.rect_filled(view, winui::PANEL, Color32::BLACK);
        let gap = self.tl.as_ref().is_some_and(|tl| tl.source_time(self.position).is_none());
        if !info.has_video {
            p.text(view.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("A sound file: no picture"), winui::font(), Color32::GRAY);
            return;
        }
        let Some(tex) = &self.texture else { return };
        let size = tex.size_vec2();
        let scale = (view.width() / size.x).min(view.height() / size.y);
        let shown = Rect::from_center_size(view.center(), size * scale);
        if !gap {
            p.image(tex.id(), shown, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if self.crop_edit && !gap && self.player.is_none() {
            self.crop_box(ui, p, shown, info);
        }
    }

    fn crop_box(&mut self, ui: &mut egui::Ui, p: &egui::Painter, shown: Rect, info: &MediaInfo) {
        let Some(edit) = &self.edit else { return };
        let Some(crop) = edit.custom_crop else { return };
        let ratio = editor::crop_ratio(&edit.crop_preset);
        let s = shown.width() / info.width.max(1) as f32;
        let to_screen = |x: u32, y: u32| shown.min + vec2(x as f32 * s, y as f32 * s);
        let box_rc = Rect::from_min_max(to_screen(crop.x, crop.y), to_screen(crop.x + crop.w, crop.y + crop.h));
        // Outside the box dimmed, the box edged, thirds while it is dragged.
        let dim = Color32::from_black_alpha(150);
        p.rect_filled(Rect::from_min_max(shown.min, pos2(shown.max.x, box_rc.min.y)), 0.0, dim);
        p.rect_filled(Rect::from_min_max(pos2(shown.min.x, box_rc.max.y), shown.max), 0.0, dim);
        p.rect_filled(Rect::from_min_max(pos2(shown.min.x, box_rc.min.y), pos2(box_rc.min.x, box_rc.max.y)), 0.0, dim);
        p.rect_filled(Rect::from_min_max(pos2(box_rc.max.x, box_rc.min.y), pos2(shown.max.x, box_rc.max.y)), 0.0, dim);
        p.rect_stroke(box_rc, 0.0, Stroke::new(1.0_f32, Color32::WHITE), StrokeKind::Inside);
        let dragging = matches!(self.drag, Some(Drag::Crop { .. }));
        if dragging {
            let thin = Stroke::new(1.0_f32, Color32::from_white_alpha(90));
            for k in [1.0, 2.0] {
                let x = box_rc.min.x + box_rc.width() * k / 3.0;
                let y = box_rc.min.y + box_rc.height() * k / 3.0;
                p.vline(x, box_rc.y_range(), thin);
                p.hline(box_rc.x_range(), y, thin);
            }
        }
        // The handles: corners always; the sides only when the box is free to change shape.
        let mut handles: Vec<Handle> = vec![(-1, -1), (1, -1), (-1, 1), (1, 1)];
        if ratio.is_none() {
            handles.extend([(0, -1), (0, 1), (-1, 0), (1, 0)]);
        }
        let at = |hd: Handle| {
            pos2(
                match hd.0 {
                    -1 => box_rc.min.x,
                    1 => box_rc.max.x,
                    _ => box_rc.center().x,
                },
                match hd.1 {
                    -1 => box_rc.min.y,
                    1 => box_rc.max.y,
                    _ => box_rc.center().y,
                },
            )
        };
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mut hot: Option<Handle> = None;
        if let Some(pt) = pointer {
            hot = handles.iter().copied().find(|hd| at(*hd).distance(pt) <= 9.0);
            if hot.is_none() && box_rc.contains(pt) {
                hot = Some((0, 0));
            }
        }
        for hd in &handles {
            let c = at(*hd);
            let rc = Rect::from_center_size(c, vec2(9.0, 9.0));
            p.rect(rc, 1.0, Color32::WHITE, Stroke::new(1.0_f32, Color32::from_black_alpha(160)), StrokeKind::Outside);
        }
        let label = format!("{} × {}", editor::even(crop.w), editor::even(crop.h));
        let lp = pos2(box_rc.center().x, (box_rc.max.y + 14.0).min(shown.max.y - 10.0));
        let galley = p.layout_no_wrap(label, winui::font(), Color32::WHITE);
        let bg = Rect::from_center_size(lp, galley.size() + vec2(10.0, 4.0));
        p.rect_filled(bg, winui::SMALL, Color32::from_black_alpha(170));
        p.galley(bg.min + vec2(5.0, 2.0), galley, Color32::WHITE);

        let resp = ui.interact(shown, egui::Id::new("ed-crop-box"), Sense::drag());
        let cursor = |hd: Handle| match hd {
            (0, 0) => CursorIcon::Move,
            (-1, -1) | (1, 1) => CursorIcon::ResizeNwSe,
            (1, -1) | (-1, 1) => CursorIcon::ResizeNeSw,
            (0, _) => CursorIcon::ResizeVertical,
            _ => CursorIcon::ResizeHorizontal,
        };
        if resp.drag_started()
            && let Some(hd) = hot
            && let Some(grab) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(Drag::Crop { handle: hd, base: crop, grab });
        }
        if let Some(Drag::Crop { handle, base, grab }) = &self.drag {
            ui.ctx().set_cursor_icon(if *handle == (0, 0) { CursorIcon::Grabbing } else { cursor(*handle) });
            if let Some(pt) = pointer {
                let new = drag_crop(*base, *handle, (pt - *grab) / s, (info.width, info.height), ratio);
                if let Some(e) = &mut self.edit {
                    e.custom_crop = Some(new);
                }
            }
            if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                self.drag = None;
            }
        } else if let Some(hd) = hot {
            ui.ctx().set_cursor_icon(cursor(hd));
        }
    }

    // ---- Under the picture: the time and the play controls ----

    fn transport(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, view: Rect, y: f32) {
        let end = self.end();
        let time = format!("{} / {}", editor::format_time(self.position), editor::format_time(end));
        winui::text_bold(p, view.min.x, o.y + y + 18.0, &time, winui::TEXT());
        let mid = view.center().x;
        let playing = self.player.is_some();
        let buttons: [(Icon, &str, f32); 5] = [
            (Icon::ToStart, "Go to the start (Home)", -78.0),
            (Icon::FrameBack, "Back one frame (←)", -44.0),
            (if playing { Icon::Pause } else { Icon::Play }, if playing { "Pause (Space)" } else { "Play (Space)" }, 0.0),
            (Icon::FrameForward, "Forward one frame (→)", 44.0),
            (Icon::ToEnd, "Go to the end (End)", 78.0),
        ];
        for (icon, tip, dx) in buttons {
            let big = dx == 0.0;
            let size = if big { vec2(40.0, 30.0) } else { vec2(30.0, 26.0) };
            let rc = Rect::from_center_size(pos2(mid + dx, o.y + y + 14.0), size);
            if icon_button(ui, rc, icon, big, true, tip).clicked() {
                let step = self.frame_step();
                match icon {
                    Icon::ToStart => self.seek(0.0),
                    Icon::FrameBack => self.seek(self.position - step),
                    Icon::Play | Icon::Pause => self.toggle_play(),
                    Icon::FrameForward => self.seek(self.position + step),
                    _ => self.seek(self.end()),
                }
            }
        }
        // The marks, at the picture's right edge.
        let rx = view.max.x;
        for (i, (label, tip)) in [("Mark in", "Mark where the export starts (I)"), ("Mark out", "Mark where the export ends (O)")].into_iter().enumerate() {
            let rc = r(pos2(rx, o.y), -176.0 + i as f32 * 88.0, y + 2.0, 84.0, 24.0);
            if winui::button(ui, rc, label, ButtonKind::Normal, false, None).on_hover_text(tip).clicked() {
                let at = self.position;
                self.change(|me| {
                    if i == 0 {
                        me.mark_in = Some(at);
                        if me.mark_out.is_some_and(|o| o <= at) {
                            me.mark_out = None;
                        }
                    } else {
                        me.mark_out = Some(at);
                        if me.mark_in.is_some_and(|i| i >= at) {
                            me.mark_in = None;
                        }
                    }
                });
            }
        }
    }

    // ---- The edits, on the right ----

    fn settings(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, w: f32, idle: bool, info: &MediaInfo) {
        let t = crate::i18n::t;
        let x0 = w - 16.0 - SIDE;
        let lw = 90.0;
        let cw = SIDE - lw;
        let mut y = 46.0;
        let video = info.has_video;
        let mut edit = self.edit.clone().unwrap_or_else(|| Edit::new(info));
        let row = |p: &egui::Painter, y: f32, s: &str| winui::label(p, o.x + x0, o.y + y + 15.0, crate::i18n::t(s), true);

        row(p, y, "Crop:");
        let crops: Vec<String> = CROP_PRESETS.iter().map(|(n, _)| t(if *n == "Custom" { "Free" } else { n }).to_owned()).collect();
        let shown = t(if edit.crop_preset == "Custom" { "Free" } else { &edit.crop_preset }).to_owned();
        let has_crop = edit.crop_preset != "Original";
        if let Some(i) = self.combo(ui, "ed-crop", r(o, x0 + lw, y, cw - 70.0, 24.0), &shown, &crops, video && idle) {
            let name = CROP_PRESETS[i].0;
            edit.crop_preset = name.to_owned();
            edit.custom_crop = match name {
                "Original" => None,
                "Custom" => Some(edit.custom_crop.unwrap_or(Crop { x: 0, y: 0, w: info.width, h: info.height })),
                _ => editor::crop_ratio(name).map(|r| editor::centered_crop(info, r)),
            };
            // A new box is shown to be placed.
            self.crop_edit = name != "Original";
            self.player = None;
        }
        let adjust = if self.crop_edit { "Done" } else { "Adjust" };
        let kind = if self.crop_edit { ButtonKind::Default } else { ButtonKind::Normal };
        if winui::button_if(ui, r(o, x0 + SIDE - 64.0, y, 64.0, 24.0), adjust, video && idle && has_crop, kind)
            .on_hover_text("Drag the box on the picture: its corners and sides to size it, inside it to move it (Enter when done)")
            .clicked()
        {
            self.crop_edit = !self.crop_edit;
            self.player = None;
        }
        y += 30.0;
        row(p, y, "Rotate:");
        let rots: Vec<String> = ROTATIONS.iter().map(|s| (*s).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-rotate", r(o, x0 + lw, y, cw, 24.0), &edit.rotate.clone(), &rots, video && idle) {
            edit.rotate = ROTATIONS[i].to_owned();
        }
        y += 30.0;
        let mut fh = edit.flip_h;
        if winui::checkbox(ui, pos2(o.x + x0, o.y + y + 3.0), &mut fh, "Flip left-right", video && idle).changed() {
            edit.flip_h = fh;
        }
        let mut fv = edit.flip_v;
        if winui::checkbox(ui, pos2(o.x + x0 + 136.0, o.y + y + 3.0), &mut fv, "Upside down", video && idle).changed() {
            edit.flip_v = fv;
        }
        y += 28.0;
        for (label, value) in [("Brightness:", &mut edit.brightness), ("Contrast:", &mut edit.contrast), ("Saturation:", &mut edit.saturation)] {
            row(p, y, label);
            let mut v = *value;
            if Self::slider(ui, r(o, x0 + lw, y, cw, 24.0), &mut v, -100.0..=100.0, video && idle) {
                *value = v.round();
            }
            y += 26.0;
        }
        row(p, y, "Speed:");
        let mut speed = edit.speed as f32;
        if Self::slider(ui, r(o, x0 + lw, y, cw, 24.0), &mut speed, 0.25..=4.0, idle) {
            edit.speed = (speed as f64 * 20.0).round() / 20.0;
        }
        y += 26.0;
        row(p, y, "Volume %:");
        let mut vol = edit.volume_percent;
        if Self::slider(ui, r(o, x0 + lw, y, cw, 24.0), &mut vol, 0.0..=300.0, idle && info.has_audio) {
            edit.volume_percent = vol.round();
        }
        y += 26.0;
        for (label, value) in [("Fade in s:", &mut edit.fade_in), ("Fade out s:", &mut edit.fade_out)] {
            row(p, y, label);
            let mut v = *value as f32;
            if Self::slider(ui, r(o, x0 + lw, y, cw, 24.0), &mut v, 0.0..=10.0, idle && info.has_audio) {
                *value = (v as f64 * 10.0).round() / 10.0;
            }
            y += 26.0;
        }
        let mut mute = edit.mute;
        if winui::checkbox(ui, pos2(o.x + x0, o.y + y + 3.0), &mut mute, "No sound", idle && info.has_audio && video).changed() {
            edit.mute = mute;
        }
        y += 28.0;
        row(p, y, "Size:");
        let sizes: Vec<String> = RESOLUTIONS.iter().map(|(n, _)| t(n).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-size", r(o, x0 + lw, y, cw, 24.0), t(&edit.resolution), &sizes, video && idle) {
            edit.resolution = RESOLUTIONS[i].0.to_owned();
        }
        y += 30.0;
        row(p, y, "Quality:");
        let qs: Vec<String> = QUALITIES.iter().map(|q| t(q).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-quality", r(o, x0 + lw, y, cw, 24.0), t(&edit.quality), &qs, video && idle) {
            edit.quality = QUALITIES[i].to_owned();
        }
        y += 30.0;
        row(p, y, "Save as:");
        let formats: Vec<String> = if video {
            ["mp4", "mkv", "webm", "mov", "mp3", "m4a", "wav"].map(String::from).to_vec()
        } else {
            ["mp3", "m4a", "wav"].map(String::from).to_vec()
        };
        let shown = self.format.clone();
        if let Some(i) = self.combo(ui, "ed-format", r(o, x0 + lw, y, cw, 24.0), &shown, &formats, idle) {
            self.format = formats[i].clone();
        }
        if self.edit.as_ref() != Some(&edit) {
            // The picture or the sound changed: playing on, it plays the change.
            let sound = self.edit.as_ref().is_some_and(|e| e.mute != edit.mute || e.volume_percent != edit.volume_percent);
            let picture = self.edit.as_ref().is_some_and(|e| {
                (e.crop_preset.as_str(), e.rotate.as_str(), e.flip_h, e.flip_v, e.brightness, e.contrast, e.saturation)
                    != (edit.crop_preset.as_str(), edit.rotate.as_str(), edit.flip_h, edit.flip_v, edit.brightness, edit.contrast, edit.saturation)
                    || (e.custom_crop != edit.custom_crop && !self.crop_edit)
            });
            self.edit = Some(edit);
            if (sound || picture) && self.player.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                self.play_from(self.position);
            }
        }
    }

    // ---- The timeline ----

    fn timeline(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, w: f32, top: f32) {
        let pal = winui::pal();
        let bar = o.y + top;
        let x = o.x + 16.0;

        // The toolbar: tools, toggles, edits, zoom; the clips and the length on the right.
        let mut bx = x;
        let mut tool = |ui: &mut egui::Ui, icon: Icon, on: bool, enabled: bool, tip: &str, gap: f32| {
            let rc = Rect::from_min_size(pos2(bx, bar), vec2(30.0, 26.0));
            bx += 34.0 + gap;
            icon_button(ui, rc, icon, on, enabled, tip).clicked()
        };
        if tool(ui, Icon::ToolSelect, self.tool == Tool::Select, true, "Selection tool (V): click a clip to select it, drag to move it, drag its edge to trim it", 0.0) {
            self.tool = Tool::Select;
        }
        if tool(ui, Icon::ToolBlade, self.tool == Tool::Blade, true, "Cut tool (C): click a clip where it should be cut", 10.0) {
            self.tool = Tool::Blade;
        }
        if tool(ui, Icon::Snap, self.snapping, true, "Snap (S): clips, edges and cuts pull onto the playhead, the marks and other clips", 0.0) {
            self.snapping = !self.snapping;
        }
        if tool(ui, Icon::Magnetic, self.magnetic, true, "Magnetic timeline: clips stay end to end, so nothing leaves a gap", 10.0) {
            let on = !self.magnetic;
            self.set_magnetic(on);
        }
        let (can_undo, can_redo) = (self.history.can_undo(), self.history.can_redo());
        if tool(ui, Icon::Undo, false, can_undo, "Undo (Ctrl+Z)", 0.0)
            && let Some(now) = self.state()
            && let Some(s) = self.history.undo(&now)
        {
            self.restore(s);
        }
        if tool(ui, Icon::Redo, false, can_redo, "Redo (Ctrl+Y)", 10.0)
            && let Some(now) = self.state()
            && let Some(s) = self.history.redo(&now)
        {
            self.restore(s);
        }
        let under = self.tl.as_ref().is_some_and(|tl| tl.clip_at(self.position).is_some());
        if tool(ui, Icon::Split, false, under, "Cut at the playhead (Ctrl+K)", 0.0) {
            self.split_at(self.position);
        }
        let any = !self.selected.is_empty();
        if tool(ui, Icon::Trash, false, any, "Remove the selected clips (Delete; Shift+Delete also closes the gap)", 10.0) {
            self.delete_selected(false);
        }
        if tool(ui, Icon::ZoomOut, false, true, "Zoom out (-)", 0.0) {
            self.zoom_by(1.0 / 1.5, None);
        }
        if tool(ui, Icon::ZoomFit, self.zoom.is_none(), true, "Show the whole timeline (\\)", 0.0) {
            self.zoom = None;
        }
        if tool(ui, Icon::ZoomIn, false, true, "Zoom in (+, or Ctrl and the wheel)", 0.0) {
            self.zoom_by(1.5, None);
        }
        if let Some(tl) = &self.tl {
            let n = tl.clips.len();
            let mut info = format!(
                "{} {}   {} {}",
                n,
                crate::i18n::t(if n == 1 { "clip" } else { "clips" }),
                crate::i18n::t("Export length"),
                editor::format_time(self.kept())
            );
            if !self.selected.is_empty() {
                info = format!("{} {}   {info}", self.selected.len(), crate::i18n::t("selected"));
            }
            let right = o.x + w - 16.0;
            let tw = winui::text_width(p, &info);
            if right - tw > bx + 8.0 {
                winui::text(p, right - tw, bar + 17.0, &info, winui::MUTED());
            }
        }

        // The ruler and the track.
        let ruler = Rect::from_min_size(pos2(x, bar + 34.0), vec2(w - 32.0, 20.0));
        let track = Rect::from_min_size(pos2(x, ruler.max.y + 2.0), vec2(w - 32.0, 64.0));
        let scrollbar = Rect::from_min_size(pos2(x, track.max.y + 6.0), vec2(w - 32.0, 8.0));
        self.track_width = track.width();
        if self.drag.is_none() {
            self.held_pps = Some(self.pps(track.width()));
        }
        let pps = self.pps(track.width());
        let visible = track.width() as f64 / pps;
        let content = (self.end() * 1.02).max(visible);
        self.scroll = self.scroll.clamp(0.0, (content - visible).max(0.0));
        // Playing past the right edge turns the page.
        if self.player.is_some() && (self.position > self.scroll + visible * 0.98 || self.position < self.scroll) {
            self.scroll = (self.position - visible * 0.05).clamp(0.0, (content - visible).max(0.0));
        }
        let scroll = self.scroll;
        let x_of = |t: f64| track.min.x + ((t - scroll) * pps) as f32;
        let t_of = |px: f32| scroll + (px - track.min.x) as f64 / pps;
        let tol = SNAP_PX as f64 / pps;

        // Wheel: pan; Ctrl and the wheel: zoom around the pointer.
        let area = Rect::from_min_max(ruler.min, scrollbar.max);
        if let Some(pt) = ui.input(|i| i.pointer.hover_pos()).filter(|pt| area.contains(*pt)) {
            let (zoom, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            if (zoom - 1.0).abs() > 1e-3 {
                self.zoom_by(zoom as f64, Some((t_of(pt.x), pt.x - track.min.x)));
            } else {
                let d = if wheel.x.abs() > wheel.y.abs() { wheel.x } else { wheel.y };
                if d.abs() > 0.0 {
                    self.scroll = (self.scroll - d as f64 / pps).clamp(0.0, (content - visible).max(0.0));
                }
            }
        }

        let tp = p.with_clip_rect(Rect::from_min_max(ruler.min, track.max).expand(1.0));
        tp.rect_filled(ruler, winui::SMALL, pal.field_off);
        tp.rect_filled(track, winui::SMALL, pal.track);

        // Ticks: as fine as leaves a label every 70 points or more.
        let steps = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0];
        let major = steps.iter().copied().find(|s| s * pps >= 70.0).unwrap_or(3600.0);
        let minor = major / 5.0;
        let first = (scroll / minor).floor() as i64;
        let last = ((scroll + visible) / minor).ceil() as i64;
        for k in first..=last {
            let tt = k as f64 * minor;
            let px = x_of(tt);
            let is_major = (k % 5) == 0;
            let hgt = if is_major { 8.0 } else { 4.0 };
            tp.vline(px, (ruler.max.y - hgt)..=ruler.max.y, Stroke::new(1.0_f32, pal.border));
            if is_major {
                tp.text(pos2(px + 3.0, ruler.min.y + 1.0), egui::Align2::LEFT_TOP, ruler_label(tt, major), egui::FontId::proportional(10.5), winui::MUTED());
            }
        }

        // The clips.
        let selected = self.selected.clone();
        if let Some(tl) = &self.tl {
            for (n, c) in tl.clips.iter().enumerate() {
                let (a, b) = (x_of(c.at), x_of(c.end()));
                if b < track.min.x || a > track.max.x {
                    continue;
                }
                let rc = Rect::from_x_y_ranges((a + 1.0)..=(b - 1.0).max(a + 2.0), (track.min.y + 4.0)..=(track.max.y - 4.0));
                let sel = selected.contains(&c.id);
                // Deep enough for white labels in either theme; a selected clip a step deeper, and edged.
                let face = if sel { pal.accent_down } else { motion::mix(pal.track, pal.accent, 0.82) };
                tp.rect_filled(rc, winui::CONTROL, face);
                // A darker band along the top for the name, the sound's place below it.
                let band = Rect::from_min_max(rc.min, pos2(rc.max.x, rc.min.y + 16.0));
                tp.rect_filled(band, egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, Color32::from_black_alpha(40));
                if rc.width() > 40.0 {
                    let label = format!("{} {}  {}", crate::i18n::t("Clip"), n + 1, editor::format_time(c.len));
                    let room = rc.width() - 10.0;
                    let shown = winui::shorten(&tp, &label, room);
                    let lp = tp.with_clip_rect(rc.shrink(2.0));
                    lp.text(pos2(rc.min.x + 6.0, rc.min.y + 2.0), egui::Align2::LEFT_TOP, shown, egui::FontId::proportional(11.0), pal.on_accent);
                    lp.text(
                        pos2(rc.min.x + 6.0, rc.max.y - 3.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{} {}", crate::i18n::t("from"), editor::format_time(c.src)),
                        egui::FontId::proportional(10.0),
                        Color32::from_white_alpha(170),
                    );
                }
                if sel {
                    tp.rect_stroke(rc, winui::CONTROL, Stroke::new(2.0_f32, pal.text), StrokeKind::Inside);
                }
            }
        }

        // Outside the marks: shaded; the marks themselves as brackets.
        let shade = Color32::from_black_alpha(if pal.dark { 110 } else { 60 });
        if let Some(i) = self.mark_in {
            let xi = x_of(i);
            tp.rect_filled(Rect::from_x_y_ranges(ruler.min.x..=xi.max(ruler.min.x), ruler.min.y..=track.max.y), 0.0, shade);
            tp.vline(xi, ruler.min.y..=track.max.y, Stroke::new(1.5_f32, pal.warn));
            tp.hline(xi..=xi + 5.0, ruler.min.y + 0.75, Stroke::new(1.5_f32, pal.warn));
        }
        if let Some(out) = self.mark_out {
            let xo = x_of(out);
            tp.rect_filled(Rect::from_x_y_ranges(xo.min(ruler.max.x)..=ruler.max.x, ruler.min.y..=track.max.y), 0.0, shade);
            tp.vline(xo, ruler.min.y..=track.max.y, Stroke::new(1.5_f32, pal.warn));
            tp.hline(xo - 5.0..=xo, ruler.min.y + 0.75, Stroke::new(1.5_f32, pal.warn));
        }

        // Interaction: the ruler scrubs; the track selects, moves, trims or cuts.
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mods = ui.input(|i| i.modifiers);
        let rr = ui.interact(ruler, egui::Id::new("ed-ruler"), Sense::click_and_drag());
        if rr.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if rr.drag_started() {
            let resume = self.player.take().is_some();
            self.drag = Some(Drag::Scrub { resume });
        }
        if (rr.clicked() || matches!(self.drag, Some(Drag::Scrub { .. })))
            && let Some(pt) = rr.interact_pointer_pos().or(pointer)
        {
            let mut tt = t_of(pt.x).clamp(0.0, self.end());
            self.snapped = None;
            if self.snapping && !mods.shift {
                let mut targets = self.tl.as_ref().map_or(vec![], Timeline::edit_points);
                targets.extend(self.mark_in);
                targets.extend(self.mark_out);
                if let Some(s) = snap(tt, &targets, tol) {
                    tt = s;
                    self.snapped = Some(s);
                }
            }
            if rr.clicked() {
                self.seek(tt);
            } else {
                self.position = tt;
            }
        }
        if let Some(Drag::Scrub { resume }) = self.drag
            && rr.drag_stopped()
        {
            self.drag = None;
            self.snapped = None;
            if resume {
                self.play_from(self.position);
            }
        }

        let tr = ui.interact(track, egui::Id::new("ed-track"), Sense::click_and_drag());
        let hit = |me: &Self, pt: Pos2| -> Hit {
            let Some(tl) = &me.tl else { return Hit::Empty };
            for c in &tl.clips {
                let (a, b) = (x_of(c.at), x_of(c.end()));
                let edge = EDGE_PX.min((b - a) / 3.0);
                if (pt.x - a).abs() <= edge {
                    return Hit::Edge(c.id, Edge::Left);
                }
                if (pt.x - b).abs() <= edge {
                    return Hit::Edge(c.id, Edge::Right);
                }
            }
            match tl.clip_at(t_of(pt.x)) {
                Some(i) => Hit::Body(tl.clips[i].id),
                None => Hit::Empty,
            }
        };
        // The cut tool: a line where the cut goes, pulled onto the playhead and marks.
        let blade_at = |me: &Self, pt: Pos2| -> (f64, bool) {
            let tt = t_of(pt.x);
            if me.snapping && !mods.shift {
                let mut targets = vec![me.position];
                targets.extend(me.mark_in);
                targets.extend(me.mark_out);
                if let Some(s) = snap(tt, &targets, tol) {
                    return (s, true);
                }
            }
            (tt, false)
        };
        if self.tool == Tool::Blade {
            if let Some(pt) = pointer.filter(|pt| track.contains(*pt)) {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                let (tt, pulled) = blade_at(self, pt);
                let bxp = x_of(tt);
                let ink = if pulled { pal.warn } else { pal.text };
                tp.vline(bxp, track.y_range(), Stroke::new(1.5_f32, ink));
                let tag = editor::format_time(tt);
                let g = tp.layout_no_wrap(tag, egui::FontId::proportional(10.5), pal.on_accent);
                let tag_rc = Rect::from_min_size(pos2(bxp + 6.0, ruler.min.y + 2.0), g.size() + vec2(8.0, 2.0));
                tp.rect_filled(tag_rc, winui::SMALL, Color32::from_black_alpha(200));
                tp.galley(tag_rc.min + vec2(4.0, 1.0), g, Color32::WHITE);
            }
            if tr.clicked()
                && let Some(pt) = tr.interact_pointer_pos()
            {
                let (tt, _) = blade_at(self, pt);
                self.split_at(tt);
            }
        } else {
            if self.drag.is_none()
                && let Some(pt) = pointer.filter(|pt| track.contains(*pt))
            {
                match hit(self, pt) {
                    Hit::Edge(..) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
                    Hit::Body(_) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
                    Hit::Empty => {}
                }
            }
            let add = mods.shift || mods.command;
            if tr.clicked()
                && let Some(pt) = tr.interact_pointer_pos()
            {
                match hit(self, pt) {
                    Hit::Body(id) | Hit::Edge(id, _) => {
                        if add {
                            if let Some(k) = self.selected.iter().position(|s| *s == id) {
                                self.selected.remove(k);
                            } else {
                                self.selected.push(id);
                            }
                        } else {
                            self.selected = vec![id];
                        }
                    }
                    Hit::Empty => {
                        if !add {
                            self.selected.clear();
                        }
                    }
                }
            }
            if tr.drag_started()
                && let Some(from) = ui.input(|i| i.pointer.press_origin())
                && let (Some(before), Some(base)) = (self.state(), self.tl.clone())
            {
                let grab = t_of(from.x);
                self.drag = Some(match hit(self, from) {
                    Hit::Edge(id, edge) => {
                        self.selected = vec![id];
                        Drag::Trim { before, base, id, edge, grab }
                    }
                    Hit::Body(id) => {
                        if !self.selected.contains(&id) {
                            if add {
                                self.selected.push(id);
                            } else {
                                self.selected = vec![id];
                            }
                        }
                        Drag::Move { before, base, ids: self.selected.clone(), grab }
                    }
                    Hit::Empty => Drag::Band { from, keep: if add { self.selected.clone() } else { vec![] } },
                });
                if !matches!(self.drag, Some(Drag::Band { .. })) {
                    // Playback would play a timeline that is moving under it.
                    self.player = None;
                }
            }
            if let Some(pt) = pointer {
                let now_t = t_of(pt.x);
                match &self.drag {
                    Some(Drag::Move { base, ids, grab, .. }) => {
                        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                        let mut delta = now_t - grab;
                        self.snapped = None;
                        if self.snapping && !self.magnetic && !mods.shift {
                            let targets = self.snap_targets(ids);
                            let mut best: Option<(f64, f64)> = None; // (adjusted delta, target)
                            for c in base.clips.iter().filter(|c| ids.contains(&c.id)) {
                                for e in [c.at, c.end()] {
                                    if let Some(s) = snap(e + delta, &targets, tol) {
                                        let d = s - e;
                                        if best.is_none_or(|(bd, _)| (d - delta).abs() < (bd - delta).abs()) {
                                            best = Some((d, s));
                                        }
                                    }
                                }
                            }
                            if let Some((d, s)) = best {
                                delta = d;
                                self.snapped = Some(s);
                            }
                        }
                        let moved = base.moved(ids, delta, self.magnetic);
                        self.tl = Some(moved);
                    }
                    Some(Drag::Trim { base, id, edge, grab, .. }) => {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        let mut delta = now_t - grab;
                        self.snapped = None;
                        if self.snapping
                            && !mods.shift
                            && let Some(c) = base.index(*id).map(|i| base.clips[i])
                        {
                            let e = if *edge == Edge::Left { c.at } else { c.end() };
                            let mut targets = self.snap_targets(&[*id]);
                            targets.retain(|t| (t - e).abs() > 1e-6 || *t == self.position);
                            if let Some(s) = snap(e + delta, &targets, tol) {
                                delta = s - e;
                                self.snapped = Some(s);
                            }
                        }
                        let trimmed = base.trimmed(*id, *edge, delta, self.magnetic);
                        self.tl = Some(trimmed);
                    }
                    Some(Drag::Band { from, keep }) => {
                        let band = Rect::from_two_pos(*from, pt);
                        let (a, b) = (t_of(band.min.x), t_of(band.max.x));
                        let mut sel = keep.clone();
                        if let Some(tl) = &self.tl {
                            for c in tl.clips.iter().filter(|c| c.end() > a && c.at < b) {
                                if !sel.contains(&c.id) {
                                    sel.push(c.id);
                                }
                            }
                        }
                        self.selected = sel;
                        let band = band.intersect(track);
                        tp.rect_filled(band, 0.0, motion::mix(Color32::TRANSPARENT, pal.accent, 0.18));
                        tp.rect_stroke(band, 0.0, Stroke::new(1.0_f32, pal.accent), StrokeKind::Inside);
                    }
                    _ => {}
                }
            }
            if tr.drag_stopped() {
                match self.drag.take() {
                    Some(Drag::Move { before, .. }) | Some(Drag::Trim { before, .. }) => self.commit(before),
                    other => {
                        if matches!(other, Some(Drag::Scrub { .. }) | Some(Drag::Scroll { .. }) | Some(Drag::Crop { .. })) {
                            self.drag = other;
                        }
                    }
                }
                self.snapped = None;
            }
        }

        // Where a drag was pulled onto, and the playhead over everything.
        if let Some(s) = self.snapped {
            tp.vline(x_of(s), ruler.min.y..=track.max.y, Stroke::new(1.0_f32, pal.warn));
        }
        let px = x_of(self.position);
        let head = winui::ERROR();
        tp.vline(px, ruler.min.y..=track.max.y, Stroke::new(1.5_f32, head));
        tp.add(egui::Shape::convex_polygon(
            vec![pos2(px - 6.0, ruler.min.y), pos2(px + 6.0, ruler.min.y), pos2(px + 6.0, ruler.min.y + 7.0), pos2(px, ruler.min.y + 13.0), pos2(px - 6.0, ruler.min.y + 7.0)],
            head,
            Stroke::NONE,
        ));

        // The scroll bar, when not all of it fits.
        if content > visible + 1e-6 {
            p.rect_filled(scrollbar, winui::SMALL, pal.field_off);
            let a = scrollbar.min.x + (scroll / content) as f32 * scrollbar.width();
            let b = scrollbar.min.x + ((scroll + visible) / content) as f32 * scrollbar.width();
            let thumb = Rect::from_x_y_ranges(a..=b.max(a + 20.0), scrollbar.y_range());
            let sr = ui.interact(scrollbar, egui::Id::new("ed-scroll"), Sense::click_and_drag());
            let hot = motion::hover(ui.ctx(), sr.id, sr.hovered() || sr.dragged());
            p.rect_filled(thumb, winui::SMALL, motion::mix(pal.border, pal.muted, hot));
            if sr.drag_started()
                && let Some(from) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = Some(Drag::Scroll { grab: from.x, base: self.scroll });
            }
            if let Some(Drag::Scroll { grab, base }) = &self.drag
                && let Some(pt) = pointer
            {
                let per = content / scrollbar.width() as f64;
                self.scroll = (base + (pt.x - grab) as f64 * per).clamp(0.0, (content - visible).max(0.0));
            }
            if sr.drag_stopped() {
                self.drag = None;
            }
        }
    }

    fn close(&mut self, ui: &mut egui::Ui, o: Pos2, w: f32, h: f32) -> Outcome<()> {
        let pressed = winui::button(ui, r(o, w - 90.0, h - 36.0, 74.0, 24.0), "Close", ButtonKind::Normal, false, None).clicked();
        // Escape closes the window only while there is nothing open: in an editor it deselects.
        let escape = self.open.is_none() && self.info.is_none() && winui::escape_pressed(ui);
        if (pressed || escape) && !self.busy() { Outcome::Closed } else { Outcome::Open }
    }
}

/// A ruler's figure: seconds alone when the ticks are under a minute apart.
fn ruler_label(t: f64, step: f64) -> String {
    let s = t.max(0.0);
    let (h, m, sec) = ((s / 3600.0) as u64, ((s % 3600.0) / 60.0) as u64, s % 60.0);
    let frac = if step < 1.0 { format!("{sec:04.1}") } else { format!("{:02}", sec.round() as u64 % 60) };
    if h > 0 { format!("{h}:{m:02}:{frac}") } else { format!("{m}:{frac}") }
}

/// The crop box `base` with `handle` dragged by `by` source pixels, kept in the picture, at
/// least 16 pixels, and of `ratio` if there is one (its corner opposite the handle stays put).
fn drag_crop(base: Crop, handle: Handle, by: egui::Vec2, frame: (u32, u32), ratio: Option<f64>) -> Crop {
    let (fw, fh) = (frame.0 as f64, frame.1 as f64);
    let (mut x0, mut y0) = (base.x as f64, base.y as f64);
    let (mut x1, mut y1) = (x0 + base.w as f64, y0 + base.h as f64);
    let (dx, dy) = (by.x as f64, by.y as f64);
    const LEAST: f64 = 16.0;
    if handle == (0, 0) {
        let nx = (x0 + dx).clamp(0.0, fw - (x1 - x0));
        let ny = (y0 + dy).clamp(0.0, fh - (y1 - y0));
        return Crop { x: nx.round() as u32, y: ny.round() as u32, w: base.w, h: base.h };
    }
    match handle.0 {
        -1 => x0 = (x0 + dx).clamp(0.0, x1 - LEAST),
        1 => x1 = (x1 + dx).clamp(x0 + LEAST, fw),
        _ => {}
    }
    match handle.1 {
        -1 => y0 = (y0 + dy).clamp(0.0, y1 - LEAST),
        1 => y1 = (y1 + dy).clamp(y0 + LEAST, fh),
        _ => {}
    }
    if let Some(r) = ratio {
        // Keep the shape: the anchor is the corner across from the handle.
        let ax = if handle.0 == -1 { base.x as f64 + base.w as f64 } else { base.x as f64 };
        let ay = if handle.1 == -1 { base.y as f64 + base.h as f64 } else { base.y as f64 };
        let room_w = if handle.0 == -1 { ax } else { fw - ax };
        let room_h = if handle.1 == -1 { ay } else { fh - ay };
        let mut w = (x1 - x0).max((y1 - y0) * r);
        w = w.min(room_w).min(room_h * r).max(LEAST);
        let h = w / r;
        x0 = if handle.0 == -1 { ax - w } else { ax };
        y0 = if handle.1 == -1 { ay - h } else { ay };
        x1 = x0 + w;
        y1 = y0 + h;
    }
    Crop { x: x0.round() as u32, y: y0.round() as u32, w: (x1 - x0).round() as u32, h: (y1 - y0).round() as u32 }
}

/// A square button with an icon in the text's colour; `on` is a toggle that is set (or the
/// play button, always shown filled).
fn icon_button(ui: &mut egui::Ui, rc: Rect, icon: Icon, on: bool, enabled: bool, tip: &str) -> egui::Response {
    let id = ui.id().with(("ed-icon", icon as u8 as i32, rc.min.x as i32, rc.min.y as i32));
    let resp = ui.interact(rc, id, if enabled { Sense::click() } else { Sense::hover() });
    let c = winui::pal();
    let down = enabled && resp.is_pointer_button_down_on();
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let size = motion::press(ui.ctx(), resp.id, down);
    let (face, edge, ink) = if !enabled {
        (c.field_off, c.border_soft, c.disabled)
    } else if on {
        (motion::mix(c.accent, c.accent_hot, hot), c.accent_edge, c.on_accent)
    } else {
        (if down { c.select } else { motion::mix(c.button, c.hover, hot) }, motion::mix(c.button_edge, c.accent, hot), c.text)
    };
    motion::scaled(ui, rc.center(), size, |ui| {
        let p = ui.painter();
        p.rect_filled(rc, winui::CONTROL, face);
        p.rect_stroke(rc, winui::CONTROL, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
        let s = rc.height().min(rc.width()) * 0.6;
        icon.plain(ink).paint_at(ui, Rect::from_center_size(rc.center(), vec2(s, s)));
    });
    winui::focus_ring(ui, &resp, rc, winui::CONTROL);
    resp.on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crop_box_stays_in_the_picture_and_its_shape() {
        let base = Crop { x: 100, y: 100, w: 400, h: 300 };
        // Free: the right edge out past the picture stops at it.
        let c = drag_crop(base, (1, 0), vec2(5000.0, 0.0), (1920, 1080), None);
        assert_eq!((c.x, c.w, c.h), (100, 1820, 300));
        // Moved: never off the picture.
        let c = drag_crop(base, (0, 0), vec2(-500.0, 2000.0), (1920, 1080), None);
        assert_eq!((c.x, c.y, c.w, c.h), (0, 780, 400, 300));
        // 1:1 from the top-left corner: the bottom-right corner stays.
        let c = drag_crop(Crop { x: 100, y: 100, w: 400, h: 400 }, (-1, -1), vec2(-50.0, -20.0), (1920, 1080), Some(1.0));
        assert_eq!((c.x + c.w, c.y + c.h, c.w, c.h), (500, 500, 450, 450));
        // Never smaller than 16 pixels.
        let c = drag_crop(base, (-1, -1), vec2(1000.0, 1000.0), (1920, 1080), None);
        assert_eq!((c.w, c.h), (16, 16));
    }

    #[test]
    fn ruler_figures() {
        assert_eq!(ruler_label(65.0, 5.0), "1:05");
        assert_eq!(ruler_label(2.5, 0.5), "0:02.5");
        assert_eq!(ruler_label(3725.0, 60.0), "1:02:05");
    }
}
