//! The media editor's window (Tasks → Media editor...): open a video or a sound file, see the
//! edited picture at any moment, mark where it starts and ends, cut parts out, and crop, flip,
//! rotate, colour, speed up, resize, change the volume and fade; then export (ffmpeg).

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use egui::{Rect, pos2};

use super::editor::{self, CROP_PRESETS, Edit, MediaInfo, Piece, QUALITIES, RESOLUTIONS, ROTATIONS};
use crate::dialogs::{Outcome, window};
use crate::winui::{self, ButtonKind, r};

const W: f32 = 860.0;
const H: f32 = 640.0;
const PREVIEW: (f32, f32) = (560.0, 315.0);

struct Export {
    done: Arc<AtomicU64>, // seconds × 1000
    total: f64,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<PathBuf, String>>,
}

pub struct MediaEditor {
    ffmpeg: Option<PathBuf>,
    file: Option<PathBuf>,
    info: Option<MediaInfo>,
    edit: Option<Edit>,
    /// Parts cut out of the selection (source seconds).
    removed: Vec<(f64, f64)>,
    position: f64,
    texture: Option<egui::TextureHandle>,
    shown_key: String,
    frame: Option<mpsc::Receiver<Result<Vec<u8>, String>>>,
    picking: Option<mpsc::Receiver<Option<PathBuf>>>,
    export: Option<Export>,
    status: String,
    open: Option<&'static str>,
    format: String,
    cut_from: Option<f64>,
}

fn ffmpeg() -> Option<PathBuf> {
    mdm_tools::tools_dir()
        .and_then(|d| mdm_tools::ffmpeg::installed(&d))
        .map(|i| i.exe)
}

impl MediaEditor {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut me = MediaEditor {
            ffmpeg: ffmpeg(),
            file: None,
            info: None,
            edit: None,
            removed: Vec::new(),
            position: 0.0,
            texture: None,
            shown_key: String::new(),
            frame: None,
            picking: None,
            export: None,
            status: crate::i18n::t("Open a video or a sound file").to_owned(),
            open: None,
            format: "mp4".into(),
            cut_from: None,
        };
        if let Some(f) = file {
            me.load(f);
        }
        me
    }

    pub fn busy(&self) -> bool {
        self.export.is_some()
    }

    fn load(&mut self, file: PathBuf) {
        let Some(ff) = self.ffmpeg.clone() else {
            self.status = crate::i18n::t("ffmpeg is needed to edit: install it in Options → Helpers").to_owned();
            return;
        };
        match editor::probe(&ff, &file) {
            Ok(info) => {
                self.edit = Some(Edit::new(&info));
                self.info = Some(info);
                self.format = if info.has_video { "mp4".into() } else { "mp3".into() };
                self.file = Some(file);
                self.removed.clear();
                self.position = 0.0;
                self.shown_key.clear();
                self.texture = None;
                self.status = String::new();
            }
            Err(e) => self.status = e,
        }
    }

    /// What is kept: the selection minus the parts cut out.
    fn pieces(&self) -> Option<Vec<Piece>> {
        let e = self.edit.as_ref()?;
        if self.removed.is_empty() {
            return None;
        }
        let mut cuts = self.removed.clone();
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = Vec::new();
        let mut at = e.start;
        for (a, b) in cuts {
            let (a, b) = (a.max(e.start), b.min(e.end));
            if b <= a {
                continue;
            }
            if a > at + 0.01 {
                out.push(Piece { start: at, end: a, gap: false });
            }
            at = at.max(b);
        }
        if e.end > at + 0.01 {
            out.push(Piece { start: at, end: e.end, gap: false });
        }
        Some(out)
    }

    fn refresh_frame(&mut self) {
        let (Some(ff), Some(file), Some(info), Some(edit)) =
            (self.ffmpeg.clone(), self.file.clone(), self.info, self.edit.as_ref())
        else {
            return;
        };
        if !info.has_video || self.frame.is_some() {
            return;
        }
        let filters = match editor::video_filters(&info, edit, Some((PREVIEW.0 as u32, PREVIEW.1 as u32))) {
            Ok(f) => f,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let key = format!("{:.2}|{}", self.position, filters.join(","));
        if key == self.shown_key {
            return;
        }
        self.shown_key = key;
        let at = self.position;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(editor::preview_frame(&ff, &file, at, &filters));
        });
        self.frame = Some(rx);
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
                    let ci = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    self.texture = Some(ctx.load_texture("media-editor-frame", ci, egui::TextureOptions::LINEAR));
                }
                Err(e) => self.status = e,
            }
        }
        if let Some(x) = &self.export
            && let Ok(result) = x.result.try_recv()
        {
            self.export = None;
            self.status = match result {
                Ok(file) => crate::i18n::fmt(
                    crate::i18n::t("Saved: {file}"),
                    &[("file", &file.display().to_string())],
                ),
                Err(e) => e,
            };
        }
    }

    fn start_export(&mut self) {
        let (Some(ff), Some(file), Some(info), Some(edit)) =
            (self.ffmpeg.clone(), self.file.clone(), self.info, self.edit.clone())
        else {
            return;
        };
        let mut edit = edit;
        edit.pieces = self.pieces();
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

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<()> {
        self.poll(ctx);
        self.refresh_frame();
        if self.export.is_some() || self.frame.is_some() || self.picking.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        window(ctx, "media-editor", "Media editor", [W, H], true, winui::BG(), |ui, o| self.body(ui, o))
    }

    fn combo(&mut self, ui: &mut egui::Ui, id: &'static str, rc: Rect, shown: &str, items: &[String], enabled: bool) -> Option<usize> {
        let p = ui.painter().clone();
        let mut open = self.open == Some(id);
        winui::combo_frame(&p, rc, open);
        winui::fit(ui, &p, rc.min.x + 4.0, rc.min.y + 15.0, shown, if enabled { winui::TEXT() } else { winui::MUTED() }, rc.max.x - 20.0, (id, 0));
        if enabled && winui::combo_arrow(ui, rc, id, open).clicked() {
            open = !open;
            self.open = open.then_some(id);
        }
        if open {
            let picked = winui::drop_list(ui, &format!("{id}-list"), rc, items, "", &mut open);
            if !open {
                self.open = None;
            }
            return picked;
        }
        None
    }

    fn slider(ui: &mut egui::Ui, rc: Rect, value: &mut f32, range: std::ops::RangeInclusive<f32>, enabled: bool) -> bool {
        ui.put(rc, egui::Slider::new(value, range).show_value(true))
            .changed()
            && enabled
    }

    fn body(&mut self, ui: &mut egui::Ui, o: egui::Pos2) -> Outcome<()> {
        let p = ui.painter().clone();
        let t = crate::i18n::t;
        let idle = self.export.is_none();

        // Open.
        if winui::button(ui, r(o, 16.0, 12.0, 100.0, 23.0), "Open...", ButtonKind::Normal, false, None).clicked()
            && idle
            && self.picking.is_none()
        {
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
        let name = self
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let about = self.info.map_or(String::new(), |i| {
            if i.has_video {
                format!("{name}   {}×{}  {:.0} fps  {}", i.width, i.height, i.fps, editor::format_time(i.duration))
            } else {
                format!("{name}   {}", editor::format_time(i.duration))
            }
        });
        winui::fit(ui, &p, o.x + 126.0, o.y + 28.0, &about, winui::TEXT(), o.x + W - 16.0, ("ed-about", 0));

        // The picture.
        let view = r(o, 16.0, 46.0, PREVIEW.0, PREVIEW.1);
        p.rect_filled(view, 0.0, egui::Color32::BLACK);
        if let Some(tex) = &self.texture {
            let size = tex.size_vec2();
            let scale = (view.width() / size.x).min(view.height() / size.y);
            let shown = Rect::from_center_size(view.center(), size * scale);
            p.image(tex.id(), shown, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        } else if self.info.is_some_and(|i| !i.has_video) {
            winui::text(&p, view.min.x + 20.0, view.center().y, t("A sound file: no picture"), egui::Color32::GRAY);
        }

        // The timeline: the selection, the parts cut out, where we are.
        let Some(info) = self.info else {
            winui::fit(ui, &p, o.x + 16.0, o.y + H - 20.0, &self.status, winui::MUTED(), o.x + W - 16.0, ("ed-status", 0));
            return self.close(ui, o);
        };
        let line = r(o, 16.0, 372.0, PREVIEW.0, 26.0);
        let x_of = |s: f64| line.min.x + (s / info.duration.max(0.001)) as f32 * line.width();
        p.rect_filled(line, 2.0, egui::Color32::from_gray(60));
        if let Some(e) = &self.edit {
            p.rect_filled(
                Rect::from_x_y_ranges(x_of(e.start)..=x_of(e.end), line.y_range()),
                2.0,
                egui::Color32::from_rgb(56, 120, 200),
            );
        }
        for (a, b) in &self.removed {
            p.rect_filled(
                Rect::from_x_y_ranges(x_of(*a)..=x_of(*b), line.y_range()),
                0.0,
                egui::Color32::from_rgb(170, 50, 50),
            );
        }
        if let Some(a) = self.cut_from {
            p.vline(x_of(a), line.y_range(), egui::Stroke::new(2.0, egui::Color32::from_rgb(230, 120, 60)));
        }
        p.vline(x_of(self.position), line.y_range(), egui::Stroke::new(2.0, egui::Color32::WHITE));
        let resp = ui.interact(line, egui::Id::unique("media-editor-timeline"), egui::Sense::click_and_drag());
        if let Some(at) = resp.interact_pointer_pos()
            && (resp.dragged() || resp.clicked())
        {
            self.position = (((at.x - line.min.x) / line.width()).clamp(0.0, 1.0) as f64) * info.duration;
        }
        winui::text(
            &p,
            o.x + 16.0,
            o.y + 416.0,
            &format!("{} / {}", editor::format_time(self.position), editor::format_time(info.duration)),
            winui::TEXT(),
        );
        let step = if info.fps > 0.0 { 1.0 / info.fps } else { 0.1 };
        let mut bx = 200.0;
        for (label, delta) in [("<< 5 s", -5.0), ("< Frame", -step), ("Frame >", step), ("5 s >>", 5.0)] {
            if winui::button(ui, r(o, bx, 402.0, 82.0, 23.0), label, ButtonKind::Normal, false, None).clicked() {
                self.position = (self.position + delta).clamp(0.0, info.duration);
            }
            bx += 88.0;
        }

        // Marks and cuts.
        let pos = self.position;
        let y = 434.0;
        if winui::button(ui, r(o, 16.0, y, 110.0, 23.0), "Set start", ButtonKind::Normal, false, None).clicked()
            && let Some(e) = &mut self.edit
        {
            e.start = pos.min(e.end - 0.05).max(0.0);
        }
        if winui::button(ui, r(o, 132.0, y, 110.0, 23.0), "Set end", ButtonKind::Normal, false, None).clicked()
            && let Some(e) = &mut self.edit
        {
            e.end = pos.max(e.start + 0.05).min(info.duration);
        }
        let cut_label = if self.cut_from.is_some() { "Cut out to here" } else { "Cut out from here" };
        if winui::button(ui, r(o, 248.0, y, 140.0, 23.0), cut_label, ButtonKind::Normal, false, None).clicked() {
            match self.cut_from.take() {
                Some(a) if (pos - a).abs() > 0.05 => self.removed.push((a.min(pos), a.max(pos))),
                Some(_) => {}
                None => self.cut_from = Some(pos),
            }
        }
        if winui::button(ui, r(o, 394.0, y, 90.0, 23.0), "Undo cut", ButtonKind::Normal, false, None).clicked() {
            self.cut_from = None;
            self.removed.pop();
        }
        if winui::button(ui, r(o, 490.0, y, 86.0, 23.0), "Reset", ButtonKind::Normal, false, None).clicked() && idle {
            self.edit = Some(Edit::new(&info));
            self.removed.clear();
            self.cut_from = None;
        }
        if let Some(e) = &self.edit {
            let kept: f64 = self
                .pieces()
                .map_or(e.end - e.start, |ps| ps.iter().map(|p| p.end - p.start).sum());
            winui::text(
                &p,
                o.x + 16.0,
                o.y + y + 46.0,
                &format!(
                    "{} {} → {}   {} {}",
                    t("Selection"),
                    editor::format_time(e.start),
                    editor::format_time(e.end),
                    t("Length after cuts"),
                    editor::format_time(kept / e.speed.max(0.01))
                ),
                winui::TEXT(),
            );
        }

        // The edits, on the right.
        let x0 = 596.0;
        let lw = 90.0;
        let cw = W - x0 - lw - 16.0;
        let mut y = 46.0;
        let video = info.has_video;
        let mut edit = self.edit.clone().unwrap_or_else(|| Edit::new(&info));
        let row = |p: &egui::Painter, y: f32, s: &str| winui::label(p, o.x + x0, o.y + y + 15.0, crate::i18n::t(s), true);

        row(&p, y, "Crop:");
        let crops: Vec<String> = CROP_PRESETS.iter().filter(|(n, _)| *n != "Custom").map(|(n, _)| t(n).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-crop", r(o, x0 + lw, y, cw, 21.0), t(&edit.crop_preset), &crops, video && idle) {
            edit.crop_preset = CROP_PRESETS.iter().filter(|(n, _)| *n != "Custom").nth(i).map(|(n, _)| (*n).to_owned()).unwrap_or_default();
            edit.custom_crop = None;
        }
        y += 30.0;
        row(&p, y, "Rotate:");
        let rots: Vec<String> = ROTATIONS.iter().map(|s| (*s).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-rotate", r(o, x0 + lw, y, cw, 21.0), &edit.rotate.clone(), &rots, video && idle) {
            edit.rotate = ROTATIONS[i].to_owned();
        }
        y += 30.0;
        let mut fh = edit.flip_h;
        if winui::checkbox(ui, pos2(o.x + x0, o.y + y + 3.0), &mut fh, "Flip left-right", video && idle).changed() {
            edit.flip_h = fh;
        }
        y += 22.0;
        let mut fv = edit.flip_v;
        if winui::checkbox(ui, pos2(o.x + x0, o.y + y + 3.0), &mut fv, "Flip upside down", video && idle).changed() {
            edit.flip_v = fv;
        }
        y += 28.0;
        for (label, value) in [("Brightness:", &mut edit.brightness), ("Contrast:", &mut edit.contrast), ("Saturation:", &mut edit.saturation)] {
            row(&p, y, label);
            let mut v = *value;
            if Self::slider(ui, r(o, x0 + lw, y, cw, 20.0), &mut v, -100.0..=100.0, video && idle) {
                *value = v.round();
            }
            y += 26.0;
        }
        row(&p, y, "Speed:");
        let mut speed = edit.speed as f32;
        if Self::slider(ui, r(o, x0 + lw, y, cw, 20.0), &mut speed, 0.25..=4.0, idle) {
            edit.speed = (speed as f64 * 20.0).round() / 20.0;
        }
        y += 26.0;
        row(&p, y, "Volume %:");
        let mut vol = edit.volume_percent;
        if Self::slider(ui, r(o, x0 + lw, y, cw, 20.0), &mut vol, 0.0..=300.0, idle && info.has_audio) {
            edit.volume_percent = vol.round();
        }
        y += 26.0;
        for (label, value) in [("Fade in s:", &mut edit.fade_in), ("Fade out s:", &mut edit.fade_out)] {
            row(&p, y, label);
            let mut v = *value as f32;
            if Self::slider(ui, r(o, x0 + lw, y, cw, 20.0), &mut v, 0.0..=10.0, idle && info.has_audio) {
                *value = (v as f64 * 10.0).round() / 10.0;
            }
            y += 26.0;
        }
        let mut mute = edit.mute;
        if winui::checkbox(ui, pos2(o.x + x0, o.y + y + 3.0), &mut mute, "No sound", idle && info.has_audio && video).changed() {
            edit.mute = mute;
        }
        y += 30.0;
        row(&p, y, "Size:");
        let sizes: Vec<String> = RESOLUTIONS.iter().map(|(n, _)| t(n).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-size", r(o, x0 + lw, y, cw, 21.0), t(&edit.resolution), &sizes, video && idle) {
            edit.resolution = RESOLUTIONS[i].0.to_owned();
        }
        y += 30.0;
        row(&p, y, "Quality:");
        let qs: Vec<String> = QUALITIES.iter().map(|q| t(q).to_owned()).collect();
        if let Some(i) = self.combo(ui, "ed-quality", r(o, x0 + lw, y, cw, 21.0), t(&edit.quality), &qs, video && idle) {
            edit.quality = QUALITIES[i].to_owned();
        }
        y += 30.0;
        row(&p, y, "Save as:");
        let formats: Vec<String> = if video {
            ["mp4", "mkv", "webm", "mov", "mp3", "m4a", "wav"].map(String::from).to_vec()
        } else {
            ["mp3", "m4a", "wav"].map(String::from).to_vec()
        };
        let shown = self.format.clone();
        if let Some(i) = self.combo(ui, "ed-format", r(o, x0 + lw, y, cw, 21.0), &shown, &formats, idle) {
            self.format = formats[i].clone();
        }
        if self.edit.as_ref() != Some(&edit) {
            self.edit = Some(edit);
        }

        // Export, its progress, and saving the frame.
        let by = H - 70.0;
        if let Some(x) = &self.export {
            let done = x.done.load(Ordering::Relaxed) as f64 / 1000.0;
            let frac = (done / x.total.max(0.001)).clamp(0.0, 1.0) as f32;
            winui::progress_bar(&p, r(o, 16.0, by + 4.0, 560.0, 16.0), Some(frac), ui.input(|i| i.time));
            if winui::button(ui, r(o, W - 236.0, by, 100.0, 23.0), "Cancel", ButtonKind::Normal, false, None).clicked() {
                x.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            if winui::button(ui, r(o, W - 236.0, by, 100.0, 23.0), "Export", ButtonKind::Default, false, None).clicked() {
                self.start_export();
            }
            if video
                && winui::button(ui, r(o, W - 130.0, by, 114.0, 23.0), "Save frame...", ButtonKind::Normal, false, None).clicked()
                && let (Some(ff), Some(file), Some(e)) = (self.ffmpeg.clone(), self.file.clone(), self.edit.clone())
                && let Ok(filters) = editor::video_filters(&info, &e, None)
            {
                let out = editor::export_path(&file, "png");
                let cmd = editor::frame_export_command(&ff, &file, &out, self.position, &filters);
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
        }
        winui::fit(ui, &p, o.x + 16.0, o.y + H - 20.0, &self.status, winui::MUTED(), o.x + W - 110.0, ("ed-status", 0));
        self.close(ui, o)
    }

    fn close(&mut self, ui: &mut egui::Ui, o: egui::Pos2) -> Outcome<()> {
        let pressed = winui::button(ui, r(o, W - 90.0, H - 34.0, 74.0, 23.0), "Close", ButtonKind::Normal, false, None).clicked();
        if (pressed || (self.open.is_none() && winui::escape_pressed(ui))) && !self.busy() {
            Outcome::Closed
        } else {
            Outcome::Open
        }
    }
}
