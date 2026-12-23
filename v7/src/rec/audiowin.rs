//! The audio recorder's window: what the PC plays and the microphone, together in one file.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::pos2;

use super::frame::{clock, size_text};
use super::recorder::{Wake, name};
use super::screen;
use super::session::{Files, Session, State, Target};
use super::shot::unique;
use super::sound::{self, Sources};
use crate::dialogs::{Outcome, window};
use crate::winui::{self, ButtonKind, r};

pub const ID: &str = "audio-recorder";
const W: f32 = 440.0;
const H: f32 = 300.0;
const RATES: [u32; 5] = [96, 128, 192, 256, 320];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Settings {
    output_dir: PathBuf,
    system_audio: bool,
    speaker: Option<String>,
    microphone: Option<String>,
    system_volume: f32,
    mic_volume: f32,
    save_wav: bool,
    save_mp3: bool,
    mp3_bitrate: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: crate::paths::home_dir().unwrap_or_default().join("Music").join("Media Downloader"),
            system_audio: true,
            speaker: None,
            microphone: None,
            system_volume: 1.0,
            mic_volume: 1.0,
            save_wav: false,
            save_mp3: true,
            mp3_bitrate: 192,
        }
    }
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("audio-recorder.json")
}

type Devices = Arc<Mutex<(Vec<String>, Vec<String>)>>;

pub struct AudioRecorder {
    st: Settings,
    devices: Devices,
    looked: Option<Instant>,
    sources: Option<Arc<Sources>>,
    session: Option<Session>,
    status: (bool, String),
    saved: Vec<PathBuf>,
    wake: Wake,
}

impl AudioRecorder {
    pub fn new(ctx: &egui::Context) -> Self {
        let c = ctx.clone();
        AudioRecorder {
            st: std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
            devices: Arc::default(),
            looked: None,
            sources: None,
            session: None,
            status: Default::default(),
            saved: Vec::new(),
            wake: Arc::new(move || c.request_repaint_of(egui::ViewportId::ROOT)),
        }
    }

    pub fn busy(&self) -> bool {
        self.session.is_some()
    }

    fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(&self.st) {
            let _ = std::fs::write(file(), b);
        }
    }

    pub fn finish(&mut self) {
        if let Some(s) = self.session.take() {
            s.stop_and_wait(Duration::from_secs(20));
        }
        self.save();
    }

    fn start(&mut self) {
        let st = &self.st;
        self.saved.clear();
        if !st.system_audio && st.microphone.is_none() {
            self.status = (true, "Choose the system sound or a microphone first".into());
            return;
        }
        if !st.save_mp3 && !st.save_wav {
            self.status = (true, "Choose MP3 or WAV first".into());
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&st.output_dir) {
            self.status = (true, format!("The folder can't be used: {e}"));
            return;
        }
        let base = |ext: &str| unique(&st.output_dir.join(format!("{}.{ext}", crate::util::local_stamp("Audio"))));
        let files = Files { mp3: st.save_mp3.then(|| (base("mp3"), st.mp3_bitrate)), wav: st.save_wav.then(|| base("wav")), ..Default::default() };
        let Some(sources) = self.sources.clone() else { return };
        let w = self.wake.clone();
        self.session = Some(Session::start(Target::Sound, files, screen::Settings::default(), sources, None, move || w()));
        self.status = Default::default();
        self.save();
    }

    fn tick(&mut self) {
        // A headset turned on since is in the list a moment later.
        if self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.looked = Some(Instant::now());
            let (d, w) = (self.devices.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let new = sound::devices();
                *d.lock().unwrap() = new;
                w();
            });
        }
        if let Some(r) = self.session.as_ref().filter(|s| s.state() == State::Done).and_then(Session::finished) {
            let why = self.session.take().and_then(|s| s.ended()).map(|e| format!("{}. ", e.1)).unwrap_or_default();
            match r {
                Ok(f) => {
                    let names: Vec<String> = f.iter().map(|f| name(f)).collect();
                    self.status = (!why.is_empty(), format!("{why}Saved: {}", names.join(", ")));
                    self.saved = f;
                }
                Err(e) => self.status = (true, e),
            }
        }
        let st = &self.st;
        let (speaker, mic) = (st.speaker.as_deref(), st.microphone.as_deref());
        if self.session.is_none() && !self.sources.as_ref().is_some_and(|s| s.is_for(st.system_audio, speaker, mic)) {
            self.sources = Some(Arc::new(Sources::open(st.system_audio, speaker, mic)));
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<()> {
        self.tick();
        // The meters move.
        ctx.request_repaint_after(Duration::from_millis(60));
        let out = window(ctx, ID, "Audio recorder", [W, H], true, winui::BG(), |ui, o| self.body(ui, o));
        if matches!(out, Outcome::Closed) {
            self.finish();
        }
        out
    }

    fn body(&mut self, ui: &mut egui::Ui, o: egui::Pos2) -> Outcome<()> {
        let p = ui.painter().clone();
        let idle = self.session.is_none();
        let (outs, ins) = self.devices.lock().unwrap().clone();

        winui::checkbox(ui, pos2(o.x + 16.0, o.y + 14.0), &mut self.st.system_audio, "System sound (what the PC plays: the other side of a call)", idle);
        let first = "Default speaker or headset".to_owned();
        let list: Vec<String> = std::iter::once(first.clone()).chain(outs).collect();
        let shown = self.st.speaker.clone().unwrap_or(first);
        if let Some(i) = super::dropdown(ui, "rec-speaker", r(o, 34.0, 36.0, W - 50.0, 24.0), &shown, &list, idle && self.st.system_audio) {
            self.st.speaker = (i > 0).then(|| list[i].clone());
        }

        winui::label(&p, o.x + 16.0, o.y + 80.0, "Microphone:", idle);
        let list: Vec<String> = ["No microphone".to_owned(), "Default microphone".to_owned()].into_iter().chain(ins).collect();
        let shown = match self.st.microphone.as_deref() {
            None => list[0].clone(),
            Some("") => list[1].clone(),
            Some(m) => m.to_owned(),
        };
        if let Some(i) = super::dropdown(ui, "rec-mic", r(o, 34.0, 86.0, W - 50.0, 24.0), &shown, &list, idle) {
            self.st.microphone = match i {
                0 => None,
                1 => Some(String::new()),
                _ => Some(list[i].clone()),
            };
        }

        let (sys, mic) = self.sources.as_ref().map_or((0.0, 0.0), |s| s.levels());
        winui::label(&p, o.x + 16.0, o.y + 127.0, "System", true);
        winui::meter(&p, r(o, 90.0, 120.0, W - 106.0, 12.0), sys);
        winui::label(&p, o.x + 16.0, o.y + 147.0, "Microphone", true);
        winui::meter(&p, r(o, 90.0, 140.0, W - 106.0, 12.0), mic);

        winui::checkbox(ui, pos2(o.x + 16.0, o.y + 169.5), &mut self.st.save_wav, "WAV", idle);
        winui::checkbox(ui, pos2(o.x + 90.0, o.y + 169.5), &mut self.st.save_mp3, "MP3", idle);
        let rates: Vec<String> = RATES.iter().map(|b| format!("{b} kbps")).collect();
        if let Some(i) = super::dropdown(ui, "rec-rate", r(o, 160.0, 164.0, 100.0, 24.0), &format!("{} kbps", self.st.mp3_bitrate), &rates, idle && self.st.save_mp3) {
            self.st.mp3_bitrate = RATES[i];
        }

        winui::label(&p, o.x + 16.0, o.y + 210.0, "Save to:", true);
        winui::fit(ui, &p, o.x + 80.0, o.y + 210.0, &self.st.output_dir.display().to_string(), winui::TEXT(), o.x + W - 104.0, ("rec-folder", 0));
        if winui::button_if(ui, r(o, W - 96.0, 196.0, 80.0, 24.0), "Change...", idle, ButtonKind::Normal).clicked() {
            // Off the window thread: a dialog held open isn't a frozen window.
            let from = self.st.output_dir.clone();
            winui::start_pick(ui.ctx(), "rec-folder-audio", move || winui::file_dialog("Save recordings to").set_directory(&from).pick_folder());
        }
        if let Some(dir) = winui::picked(ui.ctx(), "rec-folder-audio") {
            self.st.output_dir = dir;
            self.save();
        }

        // Time, status and the buttons.
        let state = self.session.as_ref().map(Session::state);
        let dot = state.map(|s| s != State::Paused);
        super::record_dot(&p, pos2(o.x + 21.0, o.y + 244.0), dot);
        let time = self.session.as_ref().map(Session::elapsed).unwrap_or_default();
        winui::text(&p, o.x + if dot.is_some() { 32.0 } else { 16.0 }, o.y + 248.0, &clock(time), winui::TEXT());
        let trouble = self.sources.as_ref().and_then(|s| s.problem()).map(|e| (true, e));
        let now = self.session.as_ref().map(|s| (false, size_text(s.bytes())));
        let (bad, text) = trouble.or(now).unwrap_or_else(|| self.status.clone());
        winui::fit(ui, &p, o.x + 100.0, o.y + 248.0, &text, if bad { winui::ERROR() } else { winui::MUTED() }, o.x + W - 16.0, ("rec-status", 0));
        let y = H - 36.0;
        let label = match state {
            None => "Record",
            Some(State::Paused) => "Resume",
            _ => "Pause",
        };
        let can = !matches!(state, Some(State::Starting | State::Saving | State::Done));
        if winui::button_if(ui, r(o, 16.0, y, 90.0, 24.0), label, can, ButtonKind::Default).clicked() {
            match (&self.session, state) {
                (Some(s), Some(State::Paused)) => s.resume(),
                (Some(s), _) => s.pause(),
                _ => self.start(),
            }
        }
        if winui::button_if(ui, r(o, 114.0, y, 90.0, 24.0), "Stop", self.session.is_some(), ButtonKind::Normal).clicked()
            && let Some(s) = &self.session
        {
            s.stop();
        }
        if winui::button(ui, r(o, 212.0, y, 110.0, 24.0), "Open folder", ButtonKind::Normal, false, None).clicked() {
            match self.saved.first() {
                Some(f) => crate::win::show_in_folder(f),
                None => {
                    let _ = std::fs::create_dir_all(&self.st.output_dir);
                    crate::launch::open(&self.st.output_dir);
                }
            }
        }
        let close = winui::button(ui, r(o, W - 96.0, y, 80.0, 24.0), "Close", ButtonKind::Normal, false, None).clicked();
        if close || winui::escape_pressed(ui) && !self.busy() { Outcome::Closed } else { Outcome::Open }
    }
}
