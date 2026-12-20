//! The audio recorder's window (Tasks → Audio recorder...), drawn with the app's own controls.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use egui::{Rect, pos2};

use super::audio::{self, MP3_BITRATES, Session, Settings, State};
use crate::dialogs::{Outcome, window};
use crate::winui::{self, ButtonKind, r};

const W: f32 = 440.0;
const H: f32 = 300.0;

pub struct AudioRecorder {
    settings: Settings,
    speakers: Vec<String>,
    mics: Vec<String>,
    session: Option<Session>,
    finishing: Option<mpsc::Receiver<Result<Vec<PathBuf>, String>>>,
    status: String,
    saved: Vec<PathBuf>,
    speaker_open: bool,
    mic_open: bool,
    rate_open: bool,
    /// The meters while nothing is recorded.
    monitor: Option<super::audio::Monitor>,
}

fn settings_file() -> Option<PathBuf> {
    Some(crate::paths::data_dir().join("audio-recorder.json"))
}

impl AudioRecorder {
    pub fn new() -> Self {
        let settings = settings_file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let (speakers, mics) = audio::devices();
        AudioRecorder {
            settings,
            speakers,
            mics,
            session: None,
            finishing: None,
            status: crate::i18n::t("Ready").to_owned(),
            saved: Vec::new(),
            speaker_open: false,
            mic_open: false,
            rate_open: false,
            monitor: None,
        }
    }

    fn save_settings(&self) {
        if let Some(f) = settings_file()
            && let Ok(text) = serde_json::to_vec_pretty(&self.settings)
        {
            let _ = std::fs::write(f, text);
        }
    }

    /// Whether closing now would lose a recording: it is stopped and saved first.
    pub fn busy(&self) -> bool {
        self.session.is_some() || self.finishing.is_some()
    }

    fn start(&mut self) {
        self.saved.clear();
        match Session::start(self.settings.clone()) {
            Ok(s) => {
                self.session = Some(s);
                self.status = crate::i18n::t("Recording").to_owned();
                self.save_settings();
            }
            Err(e) => self.status = e,
        }
    }

    fn stop(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let ffmpeg = crate::engine::tools::ffmpeg_here();
        let Some(ffmpeg) = ffmpeg else {
            self.status = crate::i18n::t(
                "ffmpeg is needed to save the recording: the app gets it by itself when online; press Stop again",
            )
            .to_owned();
            self.session = Some(session);
            return;
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(session.stop(&ffmpeg));
        });
        self.finishing = Some(rx);
        self.status = crate::i18n::t("Saving…").to_owned();
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.finishing
            && let Ok(result) = rx.try_recv()
        {
            self.finishing = None;
            match result {
                Ok(files) => {
                    self.status = crate::i18n::fmt(
                        crate::i18n::t("Saved: {files}"),
                        &[(
                            "files",
                            &files
                                .iter()
                                .filter_map(|f| f.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join(", "),
                        )],
                    );
                    self.saved = files;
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
        self.follow_monitor();
        ctx.request_repaint_after(Duration::from_millis(60));
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        window(
            ctx,
            "audio-recorder",
            "Audio recorder",
            [W, H],
            true,
            winui::BG(),
            |ui, o| self.body(ui, o),
        )
    }

    fn combo(
        ui: &mut egui::Ui,
        id: &str,
        rc: Rect,
        shown: &str,
        items: &[String],
        _open: &mut bool,
        enabled: bool,
    ) -> Option<usize> {
        super::dropdown(ui, id, rc, shown, items, enabled)
    }

    fn body(&mut self, ui: &mut egui::Ui, o: egui::Pos2) -> Outcome<()> {
        let p = ui.painter().clone();
        let idle = self.session.is_none() && self.finishing.is_none();
        let t = crate::i18n::t;

        // System sound and its device.
        let mut system = self.settings.system_audio;
        if winui::checkbox(
            ui,
            pos2(o.x + 16.0, o.y + 14.0),
            &mut system,
            "System sound (what the PC plays: the other side of a call)",
            idle,
        )
        .changed()
        {
            self.settings.system_audio = system;
        }
        let default_out = t("Default speaker or headset").to_owned();
        let mut outs = vec![default_out.clone()];
        outs.extend(self.speakers.iter().cloned());
        let shown = self.settings.speaker.clone().unwrap_or(default_out);
        if let Some(i) = Self::combo(
            ui,
            "rec-speaker",
            r(o, 34.0, 36.0, W - 50.0, 24.0),
            &shown,
            &outs,
            &mut self.speaker_open,
            idle && self.settings.system_audio,
        ) {
            self.settings.speaker = (i > 0).then(|| outs[i].clone());
        }

        // The microphone.
        winui::label(&p, o.x + 16.0, o.y + 80.0, t("Microphone:"), idle);
        let none = t("No microphone").to_owned();
        let mut ins = vec![none.clone()];
        ins.extend(self.mics.iter().cloned());
        let shown = self.settings.microphone.clone().unwrap_or(none);
        if let Some(i) = Self::combo(
            ui,
            "rec-mic",
            r(o, 34.0, 86.0, W - 50.0, 24.0),
            &shown,
            &ins,
            &mut self.mic_open,
            idle,
        ) {
            self.settings.microphone = (i > 0).then(|| ins[i].clone());
        }

        // Levels.
        let (sys, mic) = match (&self.session, &self.monitor) {
            (Some(s), _) => s.levels(),
            (None, Some(m)) => m.levels(),
            _ => (0.0, 0.0),
        };
        winui::label(&p, o.x + 16.0, o.y + 127.0, t("System"), true);
        winui::meter(&p, r(o, 90.0, 120.0, W - 106.0, 12.0), sys);
        winui::label(&p, o.x + 16.0, o.y + 147.0, t("Microphone"), true);
        winui::meter(&p, r(o, 90.0, 140.0, W - 106.0, 12.0), mic);

        // What to save.
        let mut wav = self.settings.save_wav;
        if winui::checkbox(ui, pos2(o.x + 16.0, o.y + 169.5), &mut wav, "WAV", idle).changed() {
            self.settings.save_wav = wav;
        }
        let mut mp3 = self.settings.save_mp3;
        if winui::checkbox(ui, pos2(o.x + 90.0, o.y + 169.5), &mut mp3, "MP3", idle).changed() {
            self.settings.save_mp3 = mp3;
        }
        let rates: Vec<String> = MP3_BITRATES.iter().map(|b| format!("{b} kbps")).collect();
        if let Some(i) = Self::combo(
            ui,
            "rec-rate",
            r(o, 160.0, 164.0, 100.0, 24.0),
            &format!("{} kbps", self.settings.mp3_bitrate),
            &rates,
            &mut self.rate_open,
            idle && self.settings.save_mp3,
        ) {
            self.settings.mp3_bitrate = MP3_BITRATES[i];
        }

        // Where.
        winui::label(&p, o.x + 16.0, o.y + 210.0, t("Save to:"), true);
        let folder = self.settings.output_dir.display().to_string();
        winui::fit(
            ui,
            &p,
            o.x + 80.0,
            o.y + 210.0,
            &folder,
            winui::TEXT(),
            o.x + W - 104.0,
            ("rec-folder", 0),
        );
        if winui::button(ui, r(o, W - 96.0, 196.0, 80.0, 24.0), "Change...", if idle { ButtonKind::Normal } else { ButtonKind::Disabled }, false, None)
            .clicked()
            && idle
        {
            // Off the window thread: a dialog held open isn't a frozen window.
            let title = t("Save recordings to").to_owned();
            let from = self.settings.output_dir.clone();
            winui::start_pick(ui.ctx(), "rec-folder-audio", move || {
                winui::file_dialog(&title).set_directory(&from).pick_folder()
            });
        }
        if let Some(dir) = winui::picked(ui.ctx(), "rec-folder-audio") {
            self.settings.output_dir = dir;
            self.save_settings();
        }

        // Time, status and the buttons.
        let elapsed = self.session.as_ref().map(Session::elapsed).unwrap_or_default();
        let secs = elapsed.as_secs();
        let dot = self.session.as_ref().map(|s| s.state() == State::Recording);
        super::record_dot(&p, pos2(o.x + 21.0, o.y + 244.0), dot);
        winui::text(
            &p,
            o.x + if dot.is_some() { 32.0 } else { 16.0 },
            o.y + 248.0,
            &format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60),
            winui::TEXT(),
        );
        winui::fit(
            ui,
            &p,
            o.x + 100.0,
            o.y + 248.0,
            &self.status,
            winui::MUTED(),
            o.x + W - 16.0,
            ("rec-status", 0),
        );
        let y = H - 36.0;
        let state = self.session.as_ref().map(Session::state);
        let record_label = match state {
            None => "Record",
            Some(State::Recording) => "Pause",
            Some(State::Paused) => "Resume",
        };
        if winui::button(ui, r(o, 16.0, y, 90.0, 24.0), record_label, ButtonKind::Default, false, None)
            .clicked()
            && self.finishing.is_none()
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
        if winui::button(ui, r(o, 114.0, y, 90.0, 24.0), "Stop", if self.session.is_some() { ButtonKind::Normal } else { ButtonKind::Disabled }, false, None)
            .clicked()
            && self.session.is_some()
        {
            self.stop();
        }
        if winui::button(ui, r(o, 212.0, y, 110.0, 24.0), "Open folder", ButtonKind::Normal, false, None)
            .clicked()
        {
            let _ = std::fs::create_dir_all(&self.settings.output_dir);
            crate::launch::open(&self.settings.output_dir);
        }
        let close = winui::button(ui, r(o, W - 96.0, y, 80.0, 24.0), "Close", ButtonKind::Normal, false, None)
            .clicked();
        if (close || winui::escape_pressed(ui)) && !self.busy() {
            self.save_settings();
            Outcome::Closed
        } else {
            Outcome::Open
        }
    }
}
