//! The screen recorder's window (Tasks → Screen recorder...), drawn with the app's own controls.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use egui::{Rect, pos2};

use super::screen::{
    self, ENCODERS, Engine, FRAME_RATES, Monitor, QUALITIES, RESOLUTIONS, Region, Session, Settings,
    State, WEBCAM_POSITIONS, WEBCAM_SIZES,
};
use crate::dialogs::{Outcome, window};
use crate::winui::{self, ButtonKind, r};

const W: f32 = 500.0;
const H: f32 = 430.0;

/// What ffmpeg on this PC can do, found once in the background.
#[derive(Default)]
struct Found {
    encoders: Vec<String>,
    ddagrab: bool,
    webcams: Vec<String>,
}

pub struct ScreenRecorder {
    settings: Settings,
    monitors: Vec<Monitor>,
    speakers: Vec<String>,
    mics: Vec<String>,
    found: Option<Found>,
    finding: Option<mpsc::Receiver<Found>>,
    picking: Option<mpsc::Receiver<Option<Region>>>,
    session: Option<Session>,
    finishing: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    status: String,
    saved: Option<PathBuf>,
    open: Option<&'static str>,
    /// The chosen area's frame on screen (an area, not a whole screen, is recorded).
    frame: Option<super::frame::Frame>,
    /// The meters while nothing is recorded.
    monitor: Option<super::audio::Monitor>,
}

fn settings_file() -> Option<PathBuf> {
    Some(crate::paths::data_dir().join("screen-recorder.json"))
}

fn ffmpeg() -> Option<PathBuf> {
    crate::engine::tools::ffmpeg_here()
}

impl ScreenRecorder {
    pub fn new() -> Self {
        let settings = settings_file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let (speakers, mics) = super::audio::devices();
        let finding = ffmpeg().map(|ff| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Found {
                    encoders: screen::usable_encoders(&ff),
                    ddagrab: screen::ddagrab_works(&ff),
                    webcams: screen::webcams(&ff),
                });
            });
            rx
        });
        ScreenRecorder {
            settings,
            monitors: screen::monitors(),
            speakers,
            mics,
            found: None,
            finding,
            picking: None,
            session: None,
            finishing: None,
            status: crate::i18n::t("Ready").to_owned(),
            saved: None,
            open: None,
            frame: None,
            monitor: None,
        }
        .with_frame()
    }

    /// The frame around the chosen area, shown while the window is open.
    fn with_frame(mut self) -> Self {
        self.frame = self.settings.region.map(super::frame::Frame::show);
        self
    }

    /// The area's frame was dragged: record there from now on (the same size, on the same
    /// screen), also in the middle of a recording.
    fn follow_frame(&mut self) {
        // The frame's own buttons (● REC, Pause, Resume, Stop, ✕).
        let command = self.frame.as_ref().and_then(|f| f.take_command());
        if let Some(c) = command {
            use super::frame::Command as C;
            match c {
                C::Record if self.session.is_none() && self.finishing.is_none() && self.picking.is_none() => self.start(),
                C::Pause => {
                    if let Some(s) = &mut self.session {
                        self.status = s.pause().err().unwrap_or_else(|| crate::i18n::t("Paused").to_owned());
                    }
                }
                C::Resume => {
                    if let Some(s) = &mut self.session {
                        self.status = s.resume().err().unwrap_or_else(|| crate::i18n::t("Recording").to_owned());
                    }
                }
                C::Stop => self.stop(),
                C::Forget if self.session.is_none() => {
                    // The whole screen is recorded again.
                    self.settings.region = None;
                    self.frame = None;
                    self.save_settings();
                }
                _ => {}
            }
        }
        let Some(frame) = &self.frame else { return };
        match &self.session {
            Some(s) => frame.set_status(Some(s.state() == State::Paused), s.elapsed().as_secs() as u32, s.levels()),
            None => frame.set_status(None, 0, (0.0, 0.0)),
        }
        let Some(moved) = frame.take_moved() else { return };
        let size = match &self.session {
            Some(s) => (s.region().w, s.region().h),
            None => (moved.w, moved.h),
        };
        // Kept on the screen it was on (the recording's own, while recording).
        let at = self.session.as_ref().map_or(moved, |s| s.region());
        let screen = self
            .monitors
            .iter()
            .find(|m| at.x >= m.left && at.y >= m.top && at.x < m.left + m.width && at.y < m.top + m.height)
            .or(self.monitors.first())
            .copied();
        let mut to = Region { x: moved.x, y: moved.y, w: size.0, h: size.1 };
        if let Some(m) = screen {
            to.x = to.x.clamp(m.left, (m.left + m.width - to.w).max(m.left));
            to.y = to.y.clamp(m.top, (m.top + m.height - to.h).max(m.top));
        }
        if to.x != moved.x || to.y != moved.y {
            frame.place(to);
        }
        if let Some(s) = &mut self.session {
            if let Err(e) = s.move_to(to) {
                self.status = e;
            }
        }
        if let Some(rg) = &mut self.settings.region {
            rg.x = to.x;
            rg.y = to.y;
        }
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(f) = settings_file()
            && let Ok(text) = serde_json::to_vec_pretty(&self.settings)
        {
            let _ = std::fs::write(f, text);
        }
    }

    pub fn busy(&self) -> bool {
        self.session.is_some() || self.finishing.is_some()
    }

    fn monitor(&self) -> Option<Monitor> {
        self.monitors
            .get(self.settings.monitor)
            .or_else(|| self.monitors.iter().find(|m| m.primary))
            .or(self.monitors.first())
            .copied()
    }

    /// The area to record, and the screen that holds it.
    fn target(&self) -> Option<(Region, Monitor)> {
        let mon = self.monitor()?;
        match self.settings.region {
            Some(region) => {
                let holder = self
                    .monitors
                    .iter()
                    .find(|m| {
                        region.x >= m.left
                            && region.y >= m.top
                            && region.x + region.w <= m.left + m.width
                            && region.y + region.h <= m.top + m.height
                    })
                    .copied();
                let bounds = holder.map_or(mon.rect(), |m| m.rect());
                Some((screen::normalize(region, Some(bounds)), holder.unwrap_or(mon)))
            }
            None => Some((screen::normalize(mon.rect(), None), mon)),
        }
    }

    fn start(&mut self) {
        self.saved = None;
        let Some(ff) = ffmpeg() else {
            self.status = crate::i18n::t("ffmpeg is needed to record: install it in Options → Helpers").to_owned();
            return;
        };
        let Some((region, mon)) = self.target() else {
            self.status = crate::i18n::t("No screen was found").to_owned();
            return;
        };
        let found = self.found.as_ref();
        // Desktop Duplication only for an area on one screen; else GDI.
        let engine = if found.is_some_and(|f| f.ddagrab) {
            Engine::Ddagrab { output: mon.index, origin: (mon.left, mon.top) }
        } else {
            Engine::Gdigrab
        };
        let usable = found.map(|f| f.encoders.clone()).unwrap_or_else(|| vec!["x264".into()]);
        let encoder = screen::resolve_encoder(&self.settings.encoder, &usable);
        match Session::start(self.settings.clone(), ff, region, engine, encoder) {
            Ok(s) => {
                self.session = Some(s);
                self.status = crate::i18n::t("Recording").to_owned();
                self.save_settings();
            }
            Err(e) => self.status = e,
        }
    }

    fn stop(&mut self) {
        let Some(session) = self.session.take() else { return };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(session.stop());
        });
        self.finishing = Some(rx);
        self.status = crate::i18n::t("Saving…").to_owned();
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.finding
            && let Ok(found) = rx.try_recv()
        {
            self.found = Some(found);
            self.finding = None;
        }
        if let Some(rx) = &self.picking
            && let Ok(region) = rx.try_recv()
        {
            self.picking = None;
            if let Some(region) = region.filter(|r| r.w >= 16 && r.h >= 16) {
                self.settings.region = Some(region);
                self.save_settings();
            }
            self.frame = self.settings.region.map(super::frame::Frame::show);
        }
        if let Some(s) = &mut self.session
            && let Some(why) = s.failed()
        {
            self.status = why;
            self.stop();
        }
        if let Some(rx) = &self.finishing
            && let Ok(result) = rx.try_recv()
        {
            self.finishing = None;
            match result {
                Ok(file) => {
                    self.status = crate::i18n::fmt(
                        crate::i18n::t("Saved: {file}"),
                        &[("file", &file.file_name().unwrap_or_default().to_string_lossy())],
                    );
                    self.saved = Some(file);
                }
                Err(e) => self.status = e,
            }
        }
    }

    /// The meters show the chosen sources also before Record: listened to while nothing is
    /// recorded (the recording's own levels take over while it runs).
    fn follow_monitor(&mut self) {
        if self.busy() {
            self.monitor = None;
            return;
        }
        let st = &self.settings;
        let mic = st.microphone.as_deref();
        let speaker = st.speaker.as_deref();
        if !self.monitor.as_ref().is_some_and(|m| m.is_for(st.system_audio, speaker, mic)) {
            self.monitor = Some(super::audio::Monitor::open(st.system_audio, speaker, mic));
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<()> {
        self.poll();
        self.follow_frame();
        self.follow_monitor();
        ctx.request_repaint_after(Duration::from_millis(60));
        if self.frame.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if self.busy() || self.finding.is_some() || self.picking.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        window(ctx, "screen-recorder", "Screen recorder", [W, H], true, winui::BG(), |ui, o| {
            self.body(ui, o)
        })
    }

    /// A drop-down: its shown value, its items; the index chosen.
    fn combo(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        rc: Rect,
        shown: &str,
        items: &[String],
        enabled: bool,
    ) -> Option<usize> {
        super::dropdown(ui, id, rc, shown, items, enabled)
    }

    fn body(&mut self, ui: &mut egui::Ui, o: egui::Pos2) -> Outcome<()> {
        let p = ui.painter().clone();
        let idle = self.session.is_none() && self.finishing.is_none() && self.picking.is_none();
        let t = crate::i18n::t;
        let mut y = 12.0;

        // What to record.
        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Record:"), idle);
        let mut whole: Vec<String> = self.monitors.iter().map(Monitor::label).collect();
        if whole.is_empty() {
            whole.push(t("Whole screen").to_owned());
        }
        let shown = match self.settings.region {
            Some(rg) => format!("{} {}×{} ({}, {})", t("Area"), rg.w, rg.h, rg.x, rg.y),
            None => whole.get(self.settings.monitor).cloned().unwrap_or_else(|| whole[0].clone()),
        };
        if let Some(i) = self.combo(ui, "scr-what", r(o, 110.0, y, 230.0, 24.0), &shown, &whole, idle) {
            self.settings.monitor = i;
            self.settings.region = None;
            self.frame = None;
        }
        if winui::button(ui, r(o, 348.0, y - 1.0, 136.0, 24.0), "Select area...", if idle { ButtonKind::Normal } else { ButtonKind::Disabled }, false, None)
            .clicked()
            && idle
        {
            // Out of the way while a new area is chosen.
            self.frame = None;
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(super::pick::pick_region());
            });
            self.picking = Some(rx);
        }
        y += 32.0;

        // Quality.
        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Frames:"), idle);
        let rates: Vec<String> = FRAME_RATES.iter().map(|f| format!("{f} fps")).collect();
        if let Some(i) = self.combo(ui, "scr-fps", r(o, 110.0, y, 90.0, 24.0), &format!("{} fps", self.settings.fps), &rates, idle) {
            self.settings.fps = FRAME_RATES[i];
        }
        winui::label(&p, o.x + 214.0, o.y + y + 15.0, t("Quality:"), idle);
        let qualities: Vec<String> = QUALITIES.iter().map(|(n, _)| t(n).to_owned()).collect();
        if let Some(i) = self.combo(ui, "scr-quality", r(o, 280.0, y, 100.0, 24.0), &t(&self.settings.quality.clone()).to_owned(), &qualities, idle) {
            self.settings.quality = QUALITIES[i].0.to_owned();
        }
        let sizes: Vec<String> = RESOLUTIONS.iter().map(|(n, _)| t(n).to_owned()).collect();
        if let Some(i) = self.combo(ui, "scr-size", r(o, 388.0, y, 96.0, 24.0), &t(&self.settings.resolution.clone()).to_owned(), &sizes, idle) {
            self.settings.resolution = RESOLUTIONS[i].0.to_owned();
        }
        y += 32.0;

        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Encoder:"), idle);
        let usable = self.found.as_ref().map(|f| f.encoders.clone());
        let encoders: Vec<String> = ENCODERS
            .iter()
            .map(|(n, k)| {
                let missing = *k != "auto" && usable.as_ref().is_some_and(|u| !u.iter().any(|x| x == k));
                if missing { format!("{} ({})", t(n), t("not on this PC")) } else { t(n).to_owned() }
            })
            .collect();
        let shown = ENCODERS
            .iter()
            .find(|(_, k)| *k == self.settings.encoder)
            .map_or("Auto", |(n, _)| n);
        if let Some(i) = self.combo(ui, "scr-encoder", r(o, 110.0, y, 180.0, 24.0), t(shown), &encoders, idle) {
            self.settings.encoder = ENCODERS[i].1.to_owned();
        }
        let containers = vec!["MP4".to_owned(), "MKV".to_owned()];
        let shown = self.settings.container.clone();
        if let Some(i) = self.combo(ui, "scr-container", r(o, 300.0, y, 80.0, 24.0), &shown, &containers, idle) {
            self.settings.container = containers[i].clone();
        }
        let mut mouse = self.settings.draw_mouse;
        if winui::checkbox(ui, pos2(o.x + 392.0, o.y + y + 5.0), &mut mouse, "Mouse pointer", idle).changed() {
            self.settings.draw_mouse = mouse;
        }
        y += 36.0;

        // Sound.
        let mut system = self.settings.system_audio;
        if winui::checkbox(ui, pos2(o.x + 16.0, o.y + y + 5.0), &mut system, "System sound", idle).changed() {
            self.settings.system_audio = system;
        }
        let default_out = t("Default speaker or headset").to_owned();
        let mut outs = vec![default_out.clone()];
        outs.extend(self.speakers.iter().cloned());
        let shown = self.settings.speaker.clone().unwrap_or(default_out);
        if let Some(i) = self.combo(ui, "scr-speaker", r(o, 150.0, y, 334.0, 24.0), &shown, &outs, idle && self.settings.system_audio) {
            self.settings.speaker = (i > 0).then(|| outs[i].clone());
        }
        y += 30.0;
        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Microphone:"), idle);
        let none = t("No microphone").to_owned();
        let mut ins = vec![none.clone()];
        ins.extend(self.mics.iter().cloned());
        let shown = self.settings.microphone.clone().unwrap_or(none);
        if let Some(i) = self.combo(ui, "scr-mic", r(o, 150.0, y, 334.0, 24.0), &shown, &ins, idle) {
            self.settings.microphone = (i > 0).then(|| ins[i].clone());
        }
        y += 32.0;

        // Webcam.
        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Webcam:"), idle);
        let no_cam = t("No webcam").to_owned();
        let mut cams = vec![no_cam.clone()];
        if let Some(f) = &self.found {
            cams.extend(f.webcams.iter().cloned());
        }
        let shown = self.settings.webcam.clone().unwrap_or(no_cam);
        if let Some(i) = self.combo(ui, "scr-cam", r(o, 150.0, y, 150.0, 24.0), &shown, &cams, idle) {
            self.settings.webcam = (i > 0).then(|| cams[i].clone());
        }
        let has_cam = self.settings.webcam.is_some();
        let places: Vec<String> = WEBCAM_POSITIONS.iter().map(|n| t(n).to_owned()).collect();
        let shown = self.settings.webcam_position.clone();
        if let Some(i) = self.combo(ui, "scr-cam-at", r(o, 308.0, y, 100.0, 24.0), t(&shown), &places, idle && has_cam) {
            self.settings.webcam_position = WEBCAM_POSITIONS[i].to_owned();
        }
        let cam_sizes: Vec<String> = WEBCAM_SIZES.iter().map(|(n, _)| t(n).to_owned()).collect();
        let shown = self.settings.webcam_size.clone();
        if let Some(i) = self.combo(ui, "scr-cam-size", r(o, 416.0, y, 68.0, 24.0), t(&shown), &cam_sizes, idle && has_cam) {
            self.settings.webcam_size = WEBCAM_SIZES[i].0.to_owned();
        }
        y += 36.0;

        // Levels.
        let (sys, mic) = match (&self.session, &self.monitor) {
            (Some(s), _) => s.levels(),
            (None, Some(m)) => m.levels(),
            _ => (0.0, 0.0),
        };
        winui::label(&p, o.x + 16.0, o.y + y + 7.0, t("System"), true);
        winui::meter(&p, r(o, 110.0, y, W - 126.0, 12.0), sys);
        y += 20.0;
        winui::label(&p, o.x + 16.0, o.y + y + 7.0, t("Microphone"), true);
        winui::meter(&p, r(o, 110.0, y, W - 126.0, 12.0), mic);
        y += 28.0;

        // Where.
        winui::label(&p, o.x + 16.0, o.y + y + 15.0, t("Save to:"), true);
        let folder = self.settings.output_dir.display().to_string();
        winui::fit(ui, &p, o.x + 110.0, o.y + y + 15.0, &folder, winui::TEXT(), o.x + W - 104.0, ("scr-folder", 0));
        if winui::button(ui, r(o, W - 96.0, y, 80.0, 24.0), "Change...", if idle { ButtonKind::Normal } else { ButtonKind::Disabled }, false, None).clicked()
            && idle
        {
            // Off the window thread: a dialog held open isn't a frozen window.
            let title = t("Save recordings to").to_owned();
            let from = self.settings.output_dir.clone();
            winui::start_pick(ui.ctx(), "rec-folder-scree", move || {
                winui::file_dialog(&title).set_directory(&from).pick_folder()
            });
        }
        if let Some(dir) = winui::picked(ui.ctx(), "rec-folder-scree") {
            self.settings.output_dir = dir;
            self.save_settings();
        }
        y += 36.0;

        // Time, size, status.
        let elapsed = self.session.as_ref().map(Session::elapsed).unwrap_or_default();
        let secs = elapsed.as_secs();
        let size = self.session.as_ref().map(Session::bytes).unwrap_or(0);
        let dot = self.session.as_ref().map(|s| s.state() == State::Recording);
        super::record_dot(&p, pos2(o.x + 21.0, o.y + y + 8.0), dot);
        winui::text(
            &p,
            o.x + if dot.is_some() { 32.0 } else { 16.0 },
            o.y + y + 12.0,
            &format!(
                "{:02}:{:02}:{:02}   {:.1} MB",
                secs / 3600,
                secs / 60 % 60,
                secs % 60,
                size as f64 / 1_048_576.0
            ),
            winui::TEXT(),
        );
        winui::fit(ui, &p, o.x + 180.0, o.y + y + 12.0, &self.status, winui::MUTED(), o.x + W - 16.0, ("scr-status", 0));

        // Buttons.
        let by = H - 36.0;
        let state = self.session.as_ref().map(Session::state);
        let label = match state {
            None => "Record",
            Some(State::Recording) => "Pause",
            Some(State::Paused) => "Resume",
        };
        if winui::button(ui, r(o, 16.0, by, 90.0, 24.0), label, ButtonKind::Default, false, None).clicked()
            && self.finishing.is_none()
            && self.picking.is_none()
        {
            match state {
                None => self.start(),
                Some(State::Recording) => {
                    if let Some(s) = &mut self.session {
                        self.status = s.pause().err().unwrap_or_else(|| t("Paused").to_owned());
                    }
                }
                Some(State::Paused) => {
                    if let Some(s) = &mut self.session {
                        self.status = s.resume().err().unwrap_or_else(|| t("Recording").to_owned());
                    }
                }
            }
        }
        if winui::button(ui, r(o, 114.0, by, 90.0, 24.0), "Stop", if self.session.is_some() { ButtonKind::Normal } else { ButtonKind::Disabled }, false, None).clicked()
            && self.session.is_some()
        {
            self.stop();
        }
        if winui::button(ui, r(o, 212.0, by, 110.0, 24.0), "Open folder", ButtonKind::Normal, false, None).clicked() {
            let _ = std::fs::create_dir_all(&self.settings.output_dir);
            crate::launch::open(&self.settings.output_dir);
        }
        if let Some(file) = self.saved.clone()
            && winui::button(ui, r(o, 330.0, by, 70.0, 24.0), "Play", ButtonKind::Normal, false, None).clicked()
        {
            crate::launch::open(&file);
        }
        let close = winui::button(ui, r(o, W - 76.0, by, 60.0, 24.0), "Close", ButtonKind::Normal, false, None).clicked();
        if (close || (self.open.is_none() && winui::escape_pressed(ui))) && !self.busy() {
            self.save_settings();
            Outcome::Closed
        } else {
            Outcome::Open
        }
    }
}
