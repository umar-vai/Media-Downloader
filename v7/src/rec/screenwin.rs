//! The screen recorder's window: what to record and the big REC button along the top, pages for
//! the rest on the left. (What it does is in recorder.rs.)

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::frame::{clock, size_text};
use super::hotkeys::Hotkey;
use super::library::Kind;
use super::pick::Want;
use super::recorder::{Ask, Recorder, Tone, name};
use super::screen::{self, CORNERS, FRAME_RATES, Mode, QUALITIES, Region, SIZES, SOUND_RATES, StopAfter, Then};
use super::session::State;
use crate::dialogs::{Outcome, window_ex};
use crate::icons::Icon;
use crate::motion;
use crate::winui::{self, ButtonKind, r};

pub const ID: &str = "screen-recorder";
const TITLE: &str = "Screen recorder";
const W: f32 = 736.0;
const H: f32 = 540.0;
const TOP: f32 = 92.0;
const STRIP: f32 = 28.0;
const SIDE: f32 = 124.0;
const FOOT: f32 = 34.0;
const RED: Color32 = Color32::from_rgb(214, 48, 49);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    General,
    Video,
    Sound,
    Image,
}

pub struct ScreenRecorder {
    rec: Recorder,
    page: Page,
    /// Each page's tab.
    tabs: [usize; 5],
    /// The file chosen in a list.
    chosen: Option<std::path::PathBuf>,
    scroll: f32,
    /// Which shortcut is being typed.
    typing: Option<usize>,
    custom: (String, String),
    picture: Option<(std::path::PathBuf, egui::TextureHandle)>,
    /// The program is to quit (a recording that ended by itself asked for it).
    pub exit: bool,
    /// A recording to open in the editor.
    pub edit: Option<std::path::PathBuf>,
    minimized: bool,
}

fn mode_look(m: Mode) -> (Icon, &'static str, &'static str) {
    match m {
        Mode::Area => (Icon::Area, "Area", "Record part of the screen"),
        Mode::Screen => (Icon::Screen, "Screen", "Record the whole screen"),
        Mode::Window => (Icon::Window, "Window", "Record one window, also when others cover it"),
        Mode::Mouse => (Icon::Around, "Mouse", "Record the area around the pointer, wherever it goes"),
        Mode::Webcam => (Icon::Webcam, "Webcam", "Record a webcam"),
        Mode::Sound => (Icon::Sound, "Sound", "Record only sound"),
    }
}

fn big(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

impl ScreenRecorder {
    pub fn new(ctx: &egui::Context) -> Self {
        let c = ctx.clone();
        ScreenRecorder {
            rec: Recorder::new(Arc::new(move || c.request_repaint_of(egui::ViewportId::ROOT))),
            page: Page::Home,
            tabs: [0; 5],
            chosen: None,
            scroll: 0.0,
            typing: None,
            custom: Default::default(),
            picture: None,
            exit: false,
            edit: None,
            minimized: false,
        }
    }

    pub fn busy(&self) -> bool {
        self.rec.busy()
    }

    /// Save what is being recorded: the app is quitting.
    pub fn finish(&mut self) {
        self.rec.finish();
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<()> {
        self.rec.typing_key = self.typing.is_some();
        self.rec.tick();
        let vid = egui::ViewportId::from_hash_of(("win", ID));
        for a in std::mem::take(&mut self.rec.asks) {
            match a {
                Ask::Hide => {
                    self.minimized = true;
                    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Minimized(true));
                }
                Ask::Show if self.minimized || !self.rec.busy() => {
                    self.minimized = false;
                    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
                }
                Ask::Show => crate::dialogs::raise(ctx, ID),
                Ask::Exit => self.exit = true,
            }
        }
        self.rec.keep_out(TITLE);
        // The meters move and the time runs; the bar on the screen looks after itself.
        ctx.request_repaint_after(Duration::from_millis(66));
        let on_top = self.rec.st.on_top;
        let out = window_ex(ctx, ID, TITLE, [W, H], true, winui::BG(), 0, on_top, |ui, o| self.body(ui, o));
        if matches!(out, Outcome::Closed) && self.rec.busy() {
            // Closed in the middle of a recording: that is saved, and then it closes.
            self.rec.finish();
        }
        out
    }

    fn body(&mut self, ui: &mut Ui, o: Pos2) -> Outcome<()> {
        let p = ui.painter().clone();
        let c = winui::pal();
        // The page lies on the window's face, the rest around it.
        let page = r(o, SIDE, TOP + STRIP, W - SIDE, H - TOP - STRIP - FOOT);
        p.rect_filled(page, 0.0, c.field);
        p.rect_filled(r(o, 0.0, TOP + STRIP, SIDE, H - TOP - STRIP), 0.0, c.sidebar);
        for (a, b) in [
            (pos2(o.x, o.y + TOP), pos2(o.x + W, o.y + TOP)),
            (pos2(o.x, o.y + TOP + STRIP), pos2(o.x + W, o.y + TOP + STRIP)),
            (pos2(o.x + SIDE, o.y + TOP + STRIP), pos2(o.x + SIDE, o.y + H)),
            (pos2(o.x + SIDE, o.y + H - FOOT), pos2(o.x + W, o.y + H - FOOT)),
        ] {
            p.line_segment([a, b], Stroke::new(1.0_f32, c.border_soft));
        }
        self.top(ui, o);
        self.strip(ui, o);
        self.side(ui, o);
        let at = page.min + vec2(20.0, 14.0);
        match self.page {
            Page::Home => self.home(ui, at),
            Page::General => self.general(ui, at),
            Page::Video => self.video(ui, at),
            Page::Sound => self.sound(ui, at),
            Page::Image => self.image(ui, at),
        }
        self.foot(ui, o);
        if self.typing.is_none() && winui::escape_pressed(ui) && !self.rec.busy() && ui.memory(|m| m.focused()).is_none() {
            return Outcome::Closed;
        }
        Outcome::Open
    }

    // ---- The top -----------------------------------------------------------------------------

    fn top(&mut self, ui: &mut Ui, o: Pos2) {
        let c = winui::pal();
        let p = ui.painter().clone();
        let state = self.rec.state();
        if let Some(s) = self.rec.session.clone() {
            // The modes give way to the time.
            let y = o.y + TOP / 2.0;
            super::record_dot(&p, pos2(o.x + 28.0, y - 9.0), match state {
                Some(State::Recording) => Some(true),
                Some(State::Paused) => Some(false),
                _ => None,
            });
            p.text(pos2(o.x + 44.0, y - 9.0), Align2::LEFT_CENTER, clock(s.elapsed()), big(32.0), c.text);
            let free = super::session::free_space(&self.rec.st.output_dir).map_or(String::new(), |f| format!(" of {} free", crate::util::size(f)));
            let how = if s.encoder().is_empty() { String::new() } else { format!("   {}", s.encoder()) };
            winui::text(&p, o.x + 46.0, y + 26.0, &format!("{}{free}{how}", size_text(s.bytes())), c.muted);
        } else {
            for (i, m) in Mode::ALL.into_iter().enumerate() {
                let (icon, label, tip) = mode_look(m);
                let rc = r(o, 10.0 + i as f32 * 64.0, 10.0, 62.0, TOP - 20.0);
                if tile(ui, rc, icon, label, self.rec.st.mode == m, !self.rec.busy()).on_hover_text(tip).clicked() {
                    self.rec.set_mode(m);
                    self.page = Page::Home;
                    self.tabs[0] = 0;
                }
            }
        }

        // Speaker, microphone and webcam: on or off, with what is heard.
        let (sys, mic) = self.rec.levels();
        let free = !self.rec.busy();
        let x = 414.0;
        let has_mic = self.rec.st.microphone.is_some();
        let on = self.rec.st.system_audio;
        if source(ui, r(o, x, 20.0, 40.0, 52.0), if on { Icon::Speaker } else { Icon::SpeakerOff }, on, Some(sys), free).on_hover_text(if on { "The PC's sound is recorded" } else { "The PC's sound is not recorded" }).clicked() {
            self.rec.st.system_audio = !on;
        }
        if source(ui, r(o, x + 42.0, 20.0, 40.0, 52.0), if has_mic { Icon::AudioRecorder } else { Icon::MicOff }, has_mic, Some(mic), free).on_hover_text(if has_mic { "The microphone is recorded" } else { "The microphone is not recorded" }).clicked() {
            let st = &mut self.rec.st;
            if has_mic {
                st.last_microphone = st.microphone.take();
            } else {
                st.microphone = Some(st.last_microphone.clone().unwrap_or_default());
            }
        }
        let cams = self.rec.devices.lock().unwrap().webcams.clone();
        let over = self.rec.st.webcam_over;
        let tip = if cams.is_empty() { "No webcam was found" } else if over { "The webcam is shown over the video" } else { "Show the webcam over the video" };
        if source(ui, r(o, x + 84.0, 20.0, 40.0, 52.0), Icon::Webcam, over, None, free && !cams.is_empty()).on_hover_text(tip).clicked() {
            self.rec.st.webcam_over = !over;
            if self.rec.st.webcam.is_none() {
                self.rec.st.webcam = cams.first().cloned();
            }
        }

        // Pause, REC, screenshot.
        let paused = state == Some(State::Paused);
        let can_pause = matches!(state, Some(State::Recording | State::Paused));
        let tip = self.with_key(if paused { "Go on" } else { "Pause" }, 1, self.rec.st.key_pause);
        if round(ui, pos2(o.x + 568.0, o.y + TOP / 2.0), 18.0, if paused { Icon::Play } else { Icon::Pause }, can_pause).on_hover_text(tip).clicked() {
            self.rec.pause();
        }
        let tip = self.with_key(if self.rec.busy() { "Stop" } else { "Record" }, 0, self.rec.st.key_record);
        if self.rec_button(ui, pos2(o.x + 630.0, o.y + TOP / 2.0)).on_hover_text(tip).clicked() {
            self.rec.toggle();
        }
        let tip = self.with_key(if self.rec.repeating.is_some() { "Stop taking screenshots" } else { "Screenshot" }, 2, self.rec.st.key_shot);
        if round(ui, pos2(o.x + 692.0, o.y + TOP / 2.0), 18.0, Icon::Camera, true).on_hover_text(tip).clicked() {
            self.rec.shoot();
        }
    }

    fn with_key(&self, what: &str, i: usize, k: Hotkey) -> String {
        if k.key == 0 || self.rec.key_taken(i) { what.to_owned() } else { format!("{what} ({})", k.label()) }
    }

    fn rec_button(&self, ui: &mut Ui, at: Pos2) -> egui::Response {
        const R: f32 = 32.0;
        let resp = ui.interact(Rect::from_center_size(at, vec2(R * 2.0, R * 2.0)), ui.id().with("rec"), Sense::click());
        let hot = motion::hover(ui.ctx(), resp.id, resp.hovered());
        let k = motion::press(ui.ctx(), resp.id, resp.is_pointer_button_down_on());
        let state = self.rec.state();
        let running = self.rec.busy();
        let wait = state == Some(State::Saving);
        motion::scaled(ui, at, k, |ui| {
            let p = ui.painter();
            let face = if wait { winui::MUTED() } else { motion::mix(RED, Color32::from_rgb(232, 72, 72), hot) };
            p.circle_stroke(at, R - 1.0, Stroke::new(2.0_f32, face.gamma_multiply(0.45)));
            p.circle_filled(at, R - 5.0, face);
            if resp.has_focus() {
                p.circle_stroke(at, R + 2.0, Stroke::new(1.5_f32, winui::ACCENT()));
            }
            if running {
                p.rect_filled(Rect::from_center_size(at, vec2(18.0, 18.0)), 3.0, Color32::WHITE);
            } else {
                p.text(at, Align2::CENTER_CENTER, "REC", big(15.0), Color32::WHITE);
            }
        });
        resp
    }

    fn strip(&mut self, ui: &mut Ui, o: Pos2) {
        let c = winui::pal();
        let p = ui.painter().clone();
        let base = o.y + TOP + 18.0;
        winui::fit(ui, &p, o.x + 16.0, base, &self.rec.target_text(), c.text, o.x + 440.0, "rec-target");
        let free = super::session::free_space(&self.rec.st.output_dir).map(|f| format!("{} free", crate::util::size(f))).unwrap_or_default();
        let w = winui::text_width(&p, &free);
        winui::text(&p, o.x + W - 16.0 - w, base, &free, c.muted);
        if winui::link(ui, o.x + W - 16.0 - w - 90.0, base, "Open folder") {
            let _ = std::fs::create_dir_all(&self.rec.st.output_dir);
            crate::launch::open(&self.rec.st.output_dir);
        }
    }

    fn side(&mut self, ui: &mut Ui, o: Pos2) {
        let c = winui::pal();
        for (i, (page, icon, label)) in
            [(Page::Home, Icon::Home, "Home"), (Page::General, Icon::Options, "General"), (Page::Video, Icon::Video, "Video"), (Page::Sound, Icon::Speaker, "Sound"), (Page::Image, Icon::Picture, "Image")]
                .into_iter()
                .enumerate()
        {
            let rc = r(o, 8.0, TOP + STRIP + 10.0 + i as f32 * 36.0, SIDE - 16.0, 32.0);
            let resp = ui.interact(rc, ui.id().with(("page", i)), Sense::click());
            let on = self.page == page;
            let hot = motion::hover(ui.ctx(), resp.id, resp.hovered());
            let p = ui.painter();
            let face = if on { c.select } else { c.hover.gamma_multiply(hot) };
            p.rect_filled(rc, 6.0, face);
            winui::focus_ring(ui, &resp, rc, CornerRadius::same(6));
            icon.plain(if on { c.accent } else { c.muted }).paint_at(ui, Rect::from_center_size(pos2(rc.min.x + 18.0, rc.center().y), vec2(17.0, 17.0)));
            ui.painter().text(pos2(rc.min.x + 36.0, rc.center().y), Align2::LEFT_CENTER, label, if on { winui::bold() } else { winui::font() }, c.text);
            if resp.clicked() {
                self.page = page;
                self.typing = None;
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui, o: Pos2) {
        let c = winui::pal();
        let p = ui.painter().clone();
        let base = o.y + H - FOOT + 21.0;
        let x = o.x + SIDE + 20.0;
        if let Some(t) = self.rec.shutdown {
            let left = t.saturating_duration_since(Instant::now()).as_secs();
            winui::text(&p, x, base, &format!("Windows shuts down in {left} seconds"), c.error);
            if winui::link(ui, o.x + W - 70.0, base, "Cancel") {
                self.rec.shutdown = None;
            }
            return;
        }
        let trouble = self.rec.problem().map(|e| (Tone::Bad, e));
        let counting = self.rec.counting().then(|| (Tone::Plain, "Recording begins after the count".to_owned()));
        let repeating = self.rec.repeating.map(|(_, n)| (Tone::Plain, format!("A screenshot every {}: {n} so far", crate::util::count(self.rec.st.shot_every as usize, "second"))));
        let (tone, text) = counting.or(trouble).or(repeating).unwrap_or_else(|| self.rec.status.clone());
        let ink = match tone {
            Tone::Plain => c.muted,
            Tone::Good => c.success,
            Tone::Bad => c.error,
        };
        let saved = self.rec.saved.clone().filter(|_| !self.rec.busy());
        winui::fit(ui, &p, x, base, &text, ink, o.x + W - if saved.is_some() { 170.0 } else { 16.0 }, "rec-status");
        if let Some(f) = saved {
            if winui::link(ui, o.x + W - 158.0, base, "Open") {
                crate::launch::open(&f);
            }
            if winui::link(ui, o.x + W - 108.0, base, "Show in folder") {
                crate::win::show_in_folder(&f);
            }
        }
    }

    // ---- Home --------------------------------------------------------------------------------

    fn home(&mut self, ui: &mut Ui, at: Pos2) {
        let old = self.tabs[0];
        winui::tabs(ui, at - vec2(20.0, 6.0), 0.0, &["Start", "Videos", "Images", "Sound"], &mut self.tabs[0]);
        if self.tabs[0] != old {
            (self.chosen, self.scroll) = (None, 0.0);
        }
        let at = at + vec2(0.0, 34.0);
        match self.tabs[0] {
            0 => self.start(ui, at),
            1 => self.files(ui, at, Kind::Video),
            2 => self.files(ui, at, Kind::Image),
            _ => self.files(ui, at, Kind::Sound),
        }
    }

    fn start(&mut self, ui: &mut Ui, at: Pos2) {
        let c = winui::pal();
        let p = ui.painter().clone();
        let mode = self.rec.st.mode;
        let (icon, _, title) = mode_look(mode);
        icon.plain(c.accent).paint_at(ui, Rect::from_min_size(at + vec2(0.0, 2.0), vec2(30.0, 30.0)));
        p.text(at + vec2(42.0, 1.0), Align2::LEFT_TOP, title, big(15.0), c.text);
        let how = match mode {
            Mode::Area => "Drag over the part you want. Then move it or change its size by its border, also with the sizes below.",
            Mode::Screen => "Everything on the screen, except the recorder itself.",
            Mode::Window => "Only that window, even with others in front of it. The recording ends when it is closed.",
            Mode::Mouse => "An area that follows the pointer.",
            Mode::Webcam => "The webcam's picture, with the sound chosen above.",
            Mode::Sound => "Meetings, calls, music: what the PC plays and the microphone, in one file.",
        };
        p.text(at + vec2(42.0, 21.0), Align2::LEFT_TOP, how, winui::font(), c.muted);
        let free = !self.rec.busy();
        let y = 58.0;
        let labels = |ui: &Ui, y: f32, s: &str| {
            winui::label(ui.painter(), at.x, at.y + y + 14.0, s, free);
        };
        match mode {
            Mode::Area => {
                labels(ui, y, "Area");
                let text = self.rec.st.region.map_or("Not chosen yet".to_owned(), |a| format!("{} × {}", a.w, a.h));
                let sizes: Vec<String> = SIZES.iter().map(|(w, h)| format!("{w} × {h}{}", if w < h { " (tall)" } else { "" })).collect();
                if let Some(i) = super::dropdown(ui, "rec-size", r(at, 110.0, y, 170.0, 24.0), &text, &sizes, free) {
                    self.size(SIZES[i].0, SIZES[i].1);
                }
                if winui::button_if(ui, r(at, 290.0, y, 150.0, 24.0), "Choose an area…", free, ButtonKind::Normal).clicked() {
                    self.rec.pick(Want::Area, false);
                }
                labels(ui, y + 34.0, "Another size");
                self.custom(ui, r(at, 110.0, y + 34.0, 330.0, 24.0), free);
                let recent: Vec<Region> = self.rec.st.recent.clone();
                if !recent.is_empty() {
                    labels(ui, y + 68.0, "Used before");
                    let list: Vec<String> = recent.iter().map(|a| format!("{} × {}  at {}, {}", a.w, a.h, a.x, a.y)).collect();
                    if let Some(i) = super::dropdown(ui, "rec-recent", r(at, 110.0, y + 68.0, 330.0, 24.0), "Choose one", &list, free) {
                        self.rec.set_area(recent[i]);
                    }
                }
            }
            Mode::Screen => {
                labels(ui, y, "Screen");
                let mut list: Vec<String> = self.rec.monitors.iter().map(|m| m.label()).collect();
                if list.len() > 1 {
                    list.push("All screens, as one picture".into());
                }
                let shown = if self.rec.st.all_screens { list.last().cloned() } else { list.get(self.rec.st.monitor).or(list.first()).cloned() }.unwrap_or_default();
                if let Some(i) = super::dropdown(ui, "rec-screen", r(at, 110.0, y, 330.0, 24.0), &shown, &list, free) {
                    self.rec.st.all_screens = i >= self.rec.monitors.len();
                    if !self.rec.st.all_screens {
                        self.rec.st.monitor = i;
                    }
                }
            }
            Mode::Window => {
                labels(ui, y, "Window");
                let own = self.rec.devices.lock().unwrap().windows.clone();
                let list: Vec<String> = own.iter().enumerate().map(|(i, w)| if own[..i].iter().any(|o| o.title == w.title) { format!("{} ({})", w.title, i + 1) } else { w.title.clone() }).collect();
                let shown = self.rec.window.as_ref().and_then(|w| own.iter().position(|o| o.hwnd == w.hwnd)).map(|i| list[i].clone());
                let shown = shown.or(self.rec.window.as_ref().map(|w| w.title.clone())).unwrap_or("Not chosen yet".into());
                if let Some(i) = super::dropdown(ui, "rec-window", r(at, 110.0, y, 330.0, 24.0), &shown, &list, free) {
                    self.rec.choose_window(own[i].clone());
                }
                if winui::button_if(ui, r(at, 450.0, y, 110.0, 24.0), "Click it…", free, ButtonKind::Normal).clicked() {
                    self.rec.pick(Want::Window, false);
                }
            }
            Mode::Mouse => {
                labels(ui, y, "Size");
                let (w, h) = self.rec.st.mouse_size;
                let list: Vec<String> = SIZES.iter().map(|(w, h)| format!("{w} × {h}")).collect();
                if let Some(i) = super::dropdown(ui, "rec-mouse", r(at, 110.0, y, 170.0, 24.0), &format!("{w} × {h}"), &list, free) {
                    self.rec.st.mouse_size = SIZES[i];
                }
                labels(ui, y + 34.0, "Another size");
                self.custom(ui, r(at, 110.0, y + 34.0, 330.0, 24.0), free);
            }
            Mode::Webcam => {
                labels(ui, y, "Webcam");
                self.webcam_choice(ui, r(at, 110.0, y, 330.0, 24.0), free);
            }
            Mode::Sound => {
                labels(ui, y, "Save as");
                let st = &mut self.rec.st;
                let (mut mp3, mut wav) = (st.sound_mp3, st.sound_wav);
                if winui::checkbox(ui, at + vec2(110.0, y + 5.0), &mut mp3, "MP3", free).changed() && (mp3 || wav) {
                    st.sound_mp3 = mp3;
                }
                if winui::checkbox(ui, at + vec2(180.0, y + 5.0), &mut wav, "WAV (large, exact)", free).changed() && (mp3 || wav) {
                    st.sound_wav = wav;
                }
            }
        }

        // The next steps, with their keys.
        let y = 184.0;
        let st = &self.rec.st;
        for (i, (k, n, what)) in [
            (st.key_record, 0, if self.rec.busy() { "Stop" } else { "Record, and stop" }),
            (st.key_pause, 1, "Pause, and go on"),
            (st.key_shot, 2, "Screenshot"),
            (st.key_draw, 3, "Draw on the screen"),
        ]
        .into_iter()
        .enumerate()
        {
            let by = y + i as f32 * 28.0;
            let label = k.label();
            let w = winui::text_width(&p, &label).max(24.0) + 16.0;
            let rc = r(at, 0.0, by, w, 21.0);
            p.rect_filled(rc, 5.0, c.bg);
            p.rect_stroke(rc, 5.0, Stroke::new(1.0_f32, c.border), egui::StrokeKind::Inside);
            p.text(rc.center(), Align2::CENTER_CENTER, &label, winui::font(), c.text);
            let taken = self.rec.key_taken(n);
            let note = if taken { format!("{what}: another program has this key. Choose another in General.") } else { what.to_owned() };
            p.text(pos2(at.x + 110.0, rc.center().y), Align2::LEFT_CENTER, note, winui::font(), if taken { c.error } else { c.text });
        }
        let drawing = self.rec.drawing();
        if winui::button_if(ui, r(at, 450.0, y + 84.0 - 1.0, 110.0, 24.0), if drawing { "Stop drawing" } else { "Draw" }, true, ButtonKind::Normal).clicked() {
            self.rec.draw();
        }
    }

    /// An area of a size, where the one before was (or in the middle of the screen).
    fn size(&mut self, w: i32, h: i32) {
        let on = self.rec.st.region.and_then(|a| screen::screen_at(&self.rec.monitors, a.center().0, a.center().1)).map_or_else(super::shot::here, |m| m.rect());
        let (cx, cy) = self.rec.st.region.map_or(on.center(), |a| a.center());
        self.rec.set_area(Region { x: cx - w / 2, y: cy - h / 2, w: w.min(on.w), h: h.min(on.h) }.moved_into(on));
    }

    /// Width and height, typed.
    fn custom(&mut self, ui: &mut Ui, rc: Rect, free: bool) {
        let p = ui.painter().clone();
        winui::text_field(ui, Rect::from_min_size(rc.min, vec2(70.0, 24.0)), &mut self.custom.0, "rec-w", free);
        p.text(pos2(rc.min.x + 82.0, rc.center().y), Align2::CENTER_CENTER, "×", winui::font(), winui::MUTED());
        winui::text_field(ui, Rect::from_min_size(rc.min + vec2(94.0, 0.0), vec2(70.0, 24.0)), &mut self.custom.1, "rec-h", free);
        let size = |s: &str| s.trim().parse::<i32>().ok().filter(|v| (screen::LEAST..=16384).contains(v));
        let both = size(&self.custom.0).zip(size(&self.custom.1));
        let go = winui::button_if(ui, Rect::from_min_size(rc.min + vec2(180.0, 0.0), vec2(70.0, 24.0)), "Use", free && both.is_some(), ButtonKind::Normal).clicked();
        if let Some((w, h)) = both.filter(|_| go) {
            if self.rec.st.mode == Mode::Mouse {
                self.rec.st.mouse_size = (screen::even(w.min(4096)), screen::even(h.min(4096)));
            } else {
                self.size(w, h);
            }
        }
    }

    fn webcam_choice(&mut self, ui: &mut Ui, rc: Rect, free: bool) {
        let list = self.rec.devices.lock().unwrap().webcams.clone();
        let shown = self.rec.st.webcam.clone().unwrap_or(if list.is_empty() { "No webcam was found".into() } else { "Not chosen yet".into() });
        if let Some(i) = super::dropdown(ui, "rec-cam", rc, &shown, &list, free && !list.is_empty()) {
            self.rec.st.webcam = Some(list[i].clone());
        }
    }

    fn files(&mut self, ui: &mut Ui, at: Pos2, kind: Kind) {
        const ROW: f32 = 26.0;
        const ROWS: usize = 8;
        let c = winui::pal();
        let items = self.rec.library.of(kind);
        let area = r(at, 0.0, 0.0, W - SIDE - 40.0, ROW * ROWS as f32 + 8.0);
        let p = ui.painter().clone();
        p.rect_filled(area, 6.0, c.list);
        p.rect_stroke(area, 6.0, Stroke::new(1.0_f32, c.border_soft), egui::StrokeKind::Inside);
        if items.is_empty() {
            let what = match kind {
                Kind::Video => "Your recordings will be here",
                Kind::Image => "Your screenshots will be here",
                Kind::Sound => "Your sound recordings will be here",
            };
            p.text(area.center(), Align2::CENTER_CENTER, what, winui::font(), c.muted);
        }
        let most = (items.len().saturating_sub(ROWS)) as f32 * ROW;
        if ui.rect_contains_pointer(area) {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        // The keyboard goes through the list.
        let place = self.chosen.as_ref().and_then(|c| items.iter().position(|i| &i.path == c));
        let step = ui.input(|i| i.key_pressed(egui::Key::ArrowDown) as i32 - i.key_pressed(egui::Key::ArrowUp) as i32);
        if step != 0 && !items.is_empty() && ui.memory(|m| m.focused()).is_none() {
            let n = place.map_or(0, |i| (i as i32 + step).clamp(0, items.len() as i32 - 1) as usize);
            self.chosen = Some(items[n].path.clone());
            self.scroll = self.scroll.clamp((n as f32 + 1.0 - ROWS as f32) * ROW, n as f32 * ROW);
        }
        self.scroll = self.scroll.clamp(0.0, most);
        let inner = area.shrink2(vec2(4.0, 4.0));
        let clip = p.with_clip_rect(inner);
        let first = (self.scroll / ROW) as usize;
        for (n, item) in items.iter().enumerate().skip(first).take(ROWS + 1) {
            let rc = Rect::from_min_size(pos2(inner.min.x, inner.min.y + n as f32 * ROW - self.scroll), vec2(inner.width(), ROW));
            let resp = ui.interact(rc.intersect(inner), ui.id().with(("file", &item.path)), Sense::click());
            let on = self.chosen.as_ref() == Some(&item.path);
            if on || resp.hovered() {
                clip.rect_filled(rc, 4.0, if on { c.select } else { c.hover });
            }
            let base = rc.center().y + 4.0;
            let when = crate::util::date(item.at.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
            let size = crate::util::size(item.bytes);
            winui::text(&clip, rc.min.x + 8.0, base, &winui::shorten(&p, &name(&item.path), 300.0), c.text);
            let w = winui::text_width(&p, &size);
            winui::text(&clip, rc.min.x + 390.0 - w, base, &size, c.muted);
            winui::text(&clip, rc.min.x + 410.0, base, &when, c.muted);
            if resp.clicked() {
                self.chosen = Some(item.path.clone());
            }
            if resp.double_clicked() {
                crate::launch::open(&item.path);
            }
        }
        if most > 0.0 {
            let whole = inner.height();
            let bar = whole * ROWS as f32 / items.len() as f32;
            let y = inner.min.y + (whole - bar) * self.scroll / most;
            p.rect_filled(Rect::from_min_size(pos2(inner.max.x - 4.0, y), vec2(4.0, bar)), 2.0, c.border);
        }

        // The one chosen.
        let y = area.height() + 12.0;
        let item = items.iter().find(|i| Some(&i.path) == self.chosen.as_ref()).cloned();
        let on = item.is_some();
        if let Some(i) = &item {
            let w = self.rec.wake.clone();
            if let Some(a) = self.rec.library.about(i, move || w()) {
                if self.picture.as_ref().is_none_or(|p| p.0 != i.path)
                    && let Some((w, h, px)) = &a.picture
                {
                    let img = egui::ColorImage::from_rgba_premultiplied([*w, *h], px);
                    self.picture = Some((i.path.clone(), ui.ctx().load_texture("rec-picture", img, Default::default())));
                }
                winui::text(&p, at.x + 124.0, at.y + y + 12.0, &a.text, c.muted);
            }
            let rc = r(at, 0.0, y, 112.0, 64.0);
            p.rect_filled(rc, 4.0, c.bg);
            if let Some((f, t)) = &self.picture
                && f == &i.path
            {
                let s = t.size_vec2();
                let k = (rc.width() / s.x).min(rc.height() / s.y);
                p.image(t.id(), Rect::from_center_size(rc.center(), s * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        let y = y + 36.0;
        let mut x = 124.0;
        let mut button = |ui: &mut Ui, label: &str, w: f32, on: bool| {
            let b = winui::button_if(ui, r(at, x, y, w, 26.0), label, on, ButtonKind::Normal).clicked();
            x += w + 8.0;
            b
        };
        let open = button(ui, if kind == Kind::Image { "Open" } else { "Play" }, 74.0, on);
        let edit = kind == Kind::Video && button(ui, "Edit", 74.0, on);
        let show = button(ui, "Show in folder", 110.0, on);
        let delete = button(ui, "Delete", 74.0, on) || on && ui.input(|i| i.key_pressed(egui::Key::Delete)) && ui.memory(|m| m.focused()).is_none();
        if let Some(i) = item {
            if open {
                crate::launch::open(&i.path);
            }
            if edit {
                self.edit = Some(i.path.clone());
            }
            if show {
                crate::win::show_in_folder(&i.path);
            }
            if delete {
                crate::app::recycle(&i.path);
                self.rec.library.forget(&i.path);
                self.rec.status = (Tone::Plain, format!("Moved to the Recycle Bin: {}", name(&i.path)));
                self.rec.saved = self.rec.saved.take().filter(|s| *s != i.path);
                self.chosen = None;
            }
        }
    }

    // ---- The settings ------------------------------------------------------------------------

    fn general(&mut self, ui: &mut Ui, at: Pos2) {
        winui::tabs(ui, at - vec2(20.0, 6.0), 0.0, &["Saving", "Start and stop", "Shortcuts"], &mut self.tabs[1]);
        let at = at + vec2(0.0, 40.0);
        let p = ui.painter().clone();
        let c = winui::pal();
        let free = !self.rec.busy();
        match self.tabs[1] {
            0 => {
                winui::label(&p, at.x, at.y + 14.0, "Save to", free);
                winui::fit(ui, &p, at.x + 110.0, at.y + 14.0, &self.rec.st.output_dir.display().to_string(), c.text, at.x + 440.0, "rec-dir");
                if winui::button_if(ui, r(at, 450.0, 0.0, 110.0, 24.0), "Change…", free, ButtonKind::Normal).clicked() {
                    let from = self.rec.st.output_dir.clone();
                    winui::start_pick(ui.ctx(), "rec-folder", move || winui::file_dialog("Save recordings to").set_directory(&from).pick_folder());
                }
                if let Some(d) = winui::picked(ui.ctx(), "rec-folder") {
                    self.rec.st.output_dir = d;
                    let w = self.rec.wake.clone();
                    self.rec.library.refresh(self.rec.st.output_dir.clone(), move || w());
                }
                let st = &mut self.rec.st;
                winui::checkbox(ui, at + vec2(0.0, 44.0), &mut st.hide_window, "Put this window away while recording", true);
                winui::checkbox(ui, at + vec2(0.0, 70.0), &mut st.on_top, "Keep this window above others", true);
            }
            1 => {
                let st = &mut self.rec.st;
                winui::label(&p, at.x, at.y + 14.0, "Count down", free);
                let list: Vec<String> = (0..=10).map(|n| if n == 0 { "No".into() } else { crate::util::count(n, "second") }).collect();
                let shown = list[st.countdown as usize].clone();
                if let Some(i) = super::dropdown(ui, "rec-count", r(at, 110.0, 0.0, 170.0, 24.0), &shown, &list, free) {
                    st.countdown = i as u32;
                }

                winui::label(&p, at.x, at.y + 56.0, "Stop by itself", free);
                let kinds = [(StopAfter::Never, "No"), (StopAfter::Minutes, "After a time"), (StopAfter::Megabytes, "At a size"), (StopAfter::Silence, "When it is silent")];
                let list: Vec<String> = kinds.iter().map(|k| k.1.to_owned()).collect();
                let shown = kinds.iter().find(|k| k.0 == st.stop_after).map_or("No", |k| k.1);
                if let Some(i) = super::dropdown(ui, "rec-stop", r(at, 110.0, 42.0, 170.0, 24.0), shown, &list, free) {
                    st.stop_after = kinds[i].0;
                }
                let on = free && st.stop_after != StopAfter::Never;
                match st.stop_after {
                    StopAfter::Never => {}
                    StopAfter::Minutes => number(ui, r(at, 290.0, 42.0, 150.0, 24.0), "minutes", &mut st.stop_minutes, 1, 24 * 60, on),
                    StopAfter::Megabytes => number(ui, r(at, 290.0, 42.0, 150.0, 24.0), "MB", &mut st.stop_megabytes, 10, 1_000_000, on),
                    StopAfter::Silence => number(ui, r(at, 290.0, 42.0, 150.0, 24.0), "seconds", &mut st.stop_silence, 3, 3600, on),
                }
                winui::label(&p, at.x, at.y + 90.0, "And then", on);
                let kinds = [(Then::Nothing, "Do nothing"), (Then::Again, "Begin the next recording"), (Then::Exit, "Quit Media Downloader"), (Then::ShutDown, "Shut Windows down")];
                let list: Vec<String> = kinds.iter().map(|k| k.1.to_owned()).collect();
                let shown = kinds.iter().find(|k| k.0 == st.then).map_or("", |k| k.1);
                if let Some(i) = super::dropdown(ui, "rec-then", r(at, 110.0, 76.0, 170.0, 24.0), shown, &list, on) {
                    st.then = kinds[i].0;
                }

                winui::checkbox(ui, at + vec2(0.0, 128.0), &mut st.planned, "Begin by itself at", free);
                let on = free && st.planned;
                let (mut h, mut m) = (st.planned_at / 60, st.planned_at % 60);
                number(ui, r(at, 140.0, 122.0, 56.0, 24.0), "", &mut h, 0, 23, on);
                p.text(pos2(at.x + 187.0, at.y + 134.0), Align2::CENTER_CENTER, ":", winui::bold(), winui::label_color(on));
                number(ui, r(at, 194.0, 122.0, 56.0, 24.0), "", &mut m, 0, 59, on);
                st.planned_at = h * 60 + m;
                winui::label(&p, at.x + 250.0, at.y + 136.0, "for", on);
                number(ui, r(at, 274.0, 122.0, 150.0, 24.0), "minutes", &mut st.planned_minutes, 1, 24 * 60, on);
                winui::checkbox(ui, at + vec2(400.0, 128.0), &mut st.planned_daily, "Every day", on);
                if st.planned {
                    winui::text(&p, at.x, at.y + 170.0, "Leave this window open, or put away: it begins only while the recorder is open.", c.muted);
                }
            }
            _ => {
                let names = ["Record, and stop", "Pause, and go on", "Screenshot", "Draw on the screen"];
                for (i, n) in names.into_iter().enumerate() {
                    let y = i as f32 * 34.0;
                    winui::label(&p, at.x, at.y + y + 14.0, n, true);
                    self.key_field(ui, r(at, 140.0, y, 170.0, 24.0), i);
                    if self.rec.key_taken(i) {
                        winui::text(&p, at.x + 380.0, at.y + y + 14.0, "Another program has it", c.error);
                    }
                }
                winui::text(&p, at.x, at.y + 156.0, "They work in every program while the recorder is open. Click one, then press the new keys.", c.muted);
            }
        }
    }

    fn key_field(&mut self, ui: &mut Ui, rc: Rect, i: usize) {
        let c = winui::pal();
        let st = &mut self.rec.st;
        let k = [&mut st.key_record, &mut st.key_pause, &mut st.key_shot, &mut st.key_draw].into_iter().nth(i).unwrap();
        let resp = ui.interact(rc, ui.id().with(("key", i)), Sense::click());
        let on = self.typing == Some(i);
        let p = ui.painter();
        p.rect_filled(rc, 4.0, c.field);
        p.rect_stroke(rc, 4.0, Stroke::new(1.0_f32, if on { c.accent } else { c.field_edge }), egui::StrokeKind::Inside);
        let text = if on { "Press the keys…".to_owned() } else { k.label() };
        p.text(pos2(rc.min.x + 8.0, rc.center().y), Align2::LEFT_CENTER, text, winui::font(), if on { c.muted } else { c.text });
        if resp.clicked() {
            self.typing = if on { None } else { Some(i) };
        } else if on && ui.input(|i| i.pointer.any_click()) {
            self.typing = None;
        }
        if on {
            let press = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            match press {
                Some((egui::Key::Escape, _)) => self.typing = None,
                Some((key, m)) => {
                    if let Some(new) = Hotkey::from_press(key, m) {
                        *k = new;
                        self.typing = None;
                    }
                }
                None => {}
            }
        }
        if k.key != 0 && !on && winui::link(ui, rc.max.x + 10.0, rc.center().y + 2.0, "Remove") {
            *k = Hotkey::default();
        }
    }

    fn video(&mut self, ui: &mut Ui, at: Pos2) {
        winui::tabs(ui, at - vec2(20.0, 6.0), 0.0, &["Picture", "Mouse", "Webcam", "Logo and text"], &mut self.tabs[2]);
        let at = at + vec2(0.0, 40.0);
        let p = ui.painter().clone();
        let c = winui::pal();
        let free = !self.rec.busy();
        let hevc_here = self.rec.devices.lock().unwrap().hevc;
        let from = self.rec.source_size();
        match self.tabs[2] {
            0 => {
                let st = &mut self.rec.st;
                let label = |y: f32, s: &str| {
                    winui::label(&p, at.x, at.y + y + 14.0, s, free);
                };
                label(0.0, "Resolution");
                let (list, heights): (Vec<String>, Vec<u32>) = screen::resolutions(from).into_iter().unzip();
                // One that this picture doesn't reach leaves it as it is: "Full size".
                let shown = heights.iter().position(|h| *h == st.height).unwrap_or(0);
                if let Some(i) = super::dropdown(ui, "rec-height", r(at, 110.0, 0.0, 250.0, 24.0), &list[shown], &list, free) {
                    st.height = heights[i];
                }
                label(34.0, "Quality");
                let list: Vec<String> = QUALITIES.iter().map(|q| q.0.to_owned()).collect();
                let shown = QUALITIES.iter().find(|q| q.1 == st.level).map_or(format!("{}", st.level), |q| q.0.to_owned());
                if let Some(i) = super::dropdown(ui, "rec-quality", r(at, 110.0, 34.0, 250.0, 24.0), &shown, &list, free) {
                    st.level = QUALITIES[i].1;
                }
                winui::text(&p, at.x + 372.0, at.y + 48.0, "Sharpness and file size", c.muted);
                label(68.0, "Frames");
                let list: Vec<String> = FRAME_RATES.iter().map(|f| format!("{f} a second")).collect();
                if let Some(i) = super::dropdown(ui, "rec-fps", r(at, 110.0, 68.0, 250.0, 24.0), &format!("{} a second", st.fps), &list, free) {
                    st.fps = FRAME_RATES[i];
                }
                label(102.0, "Format");
                let list = ["H.264 (plays everywhere)".to_owned(), "H.265 (smaller files)".to_owned()];
                if let Some(i) = super::dropdown(ui, "rec-codec", r(at, 110.0, 102.0, 250.0, 24.0), &list[st.hevc as usize], &list, free) {
                    st.hevc = i == 1;
                }
                if st.hevc {
                    let note = if hevc_here { "If the PC goes off while recording, an H.265 recording is lost; H.264 is not." } else { "This PC's graphics card has no H.265: it will be slow." };
                    winui::text(&p, at.x, at.y + 176.0, note, c.warn);
                }
                let mut gpu = !st.no_gpu;
                if winui::checkbox(ui, at + vec2(0.0, 142.0), &mut gpu, "Use the graphics card (hardly slows the PC down)", free).changed() {
                    st.no_gpu = !gpu;
                }
            }
            1 => {
                let st = &mut self.rec.st;
                winui::checkbox(ui, at, &mut st.draw_mouse, "Show the pointer", free);
                winui::checkbox(ui, at + vec2(0.0, 28.0), &mut st.clicks, "Show clicks: a red ring for the left button, blue for the right", free);
                let on = free && st.draw_mouse;
                winui::checkbox(ui, at + vec2(0.0, 56.0), &mut st.highlight, "A yellow light around the pointer", on);
            }
            2 => {
                winui::label(&p, at.x, at.y + 14.0, "Webcam", free);
                self.webcam_choice(ui, r(at, 110.0, 0.0, 330.0, 24.0), free);
                let st = &mut self.rec.st;
                winui::checkbox(ui, at + vec2(0.0, 42.0), &mut st.webcam_over, "Show it over the video", free && st.webcam.is_some());
                let on = free && st.webcam_over && st.webcam.is_some();
                winui::label(&p, at.x, at.y + 86.0, "Where", on);
                corner(ui, "rec-cam-corner", r(at, 110.0, 72.0, 170.0, 24.0), &mut st.webcam_corner, on);
                winui::label(&p, at.x, at.y + 120.0, "Size", on);
                let sizes = [(12, "Small"), (20, "Medium"), (30, "Large"), (45, "Very large")];
                let list: Vec<String> = sizes.iter().map(|s| s.1.to_owned()).collect();
                let shown = sizes.iter().min_by_key(|s| st.webcam_share.abs_diff(s.0)).unwrap().1;
                if let Some(i) = super::dropdown(ui, "rec-cam-size", r(at, 110.0, 106.0, 170.0, 24.0), shown, &list, on) {
                    st.webcam_share = sizes[i].0;
                }
                winui::checkbox(ui, at + vec2(0.0, 148.0), &mut st.webcam_round, "Round", on);
                winui::checkbox(ui, at + vec2(110.0, 148.0), &mut st.webcam_mirror, "As in a mirror", free && st.webcam.is_some());
            }
            _ => {
                winui::label(&p, at.x, at.y + 14.0, "Logo", free);
                let shown = self.rec.st.logo.as_ref().map_or("None".into(), |l| name(l));
                winui::fit(ui, &p, at.x + 110.0, at.y + 14.0, &shown, c.text, at.x + 340.0, "rec-logo");
                if winui::button_if(ui, r(at, 350.0, 0.0, 100.0, 24.0), "Choose…", free, ButtonKind::Normal).clicked() {
                    winui::start_pick(ui.ctx(), "rec-logo", move || winui::file_dialog("Choose a logo").add_filter("Pictures", &["png", "jpg", "jpeg", "webp"]).pick_file());
                }
                if let Some(f) = winui::picked(ui.ctx(), "rec-logo") {
                    self.rec.st.logo = Some(f);
                }
                let st = &mut self.rec.st;
                let on = free && st.logo.is_some();
                if winui::button_if(ui, r(at, 460.0, 0.0, 100.0, 24.0), "Remove", on, ButtonKind::Normal).clicked() {
                    st.logo = None;
                }
                winui::label(&p, at.x, at.y + 48.0, "Where", on);
                corner(ui, "rec-logo-corner", r(at, 110.0, 34.0, 170.0, 24.0), &mut st.logo_corner, on);
                winui::label(&p, at.x + 300.0, at.y + 48.0, "Solid", on);
                let list: Vec<String> = [100, 80, 60, 40, 20].iter().map(|v| format!("{v}%")).collect();
                if let Some(i) = super::dropdown(ui, "rec-logo-solid", r(at, 350.0, 34.0, 100.0, 24.0), &format!("{}%", st.logo_opacity), &list, on) {
                    st.logo_opacity = 100 - i as u32 * 20;
                }
                winui::label(&p, at.x, at.y + 106.0, "Text", free);
                winui::text_field(ui, r(at, 110.0, 92.0, 340.0, 24.0), &mut st.label, "rec-label", free);
                let on = free && !st.label.trim().is_empty();
                winui::label(&p, at.x, at.y + 140.0, "Where", on);
                corner(ui, "rec-label-corner", r(at, 110.0, 126.0, 170.0, 24.0), &mut st.label_corner, on);
            }
        }
    }

    fn sound(&mut self, ui: &mut Ui, at: Pos2) {
        let p = ui.painter().clone();
        let free = !self.rec.busy();
        let (speakers, mics) = {
            let d = self.rec.devices.lock().unwrap();
            (d.speakers.clone(), d.mics.clone())
        };
        let (sys, mic) = self.rec.levels();
        let st = &mut self.rec.st;
        winui::checkbox(ui, at + vec2(0.0, 6.0), &mut st.system_audio, "The PC's sound", free);
        let first = "Windows' default speaker".to_owned();
        let list: Vec<String> = std::iter::once(first.clone()).chain(speakers).collect();
        let on = st.system_audio;
        if let Some(i) = super::dropdown(ui, "rec-speaker", r(at, 150.0, 0.0, 410.0, 24.0), &st.speaker.clone().unwrap_or(first), &list, free && on) {
            st.speaker = (i > 0).then(|| list[i].clone());
        }
        winui::label(&p, at.x + 150.0, at.y + 48.0, "Loudness", on);
        volume(ui, r(at, 214.0, 34.0, 190.0, 24.0), "rec-vol-sys", &mut st.system_volume, on);
        level_bar(&p, r(at, 460.0, 42.0, 100.0, 8.0), sys);

        let mut has = st.microphone.is_some();
        if winui::checkbox(ui, at + vec2(0.0, 90.0), &mut has, "The microphone", free).changed() {
            if has {
                st.microphone = Some(st.last_microphone.clone().unwrap_or_default());
            } else {
                st.last_microphone = st.microphone.take();
            }
        }
        let first = "Windows' default microphone".to_owned();
        let list: Vec<String> = std::iter::once(first.clone()).chain(mics).collect();
        let shown = st.microphone.clone().or(st.last_microphone.clone()).filter(|m| !m.is_empty()).unwrap_or(first);
        if let Some(i) = super::dropdown(ui, "rec-mic", r(at, 150.0, 84.0, 410.0, 24.0), &shown, &list, free && has) {
            st.microphone = Some(if i > 0 { list[i].clone() } else { String::new() });
        }
        winui::label(&p, at.x + 150.0, at.y + 132.0, "Loudness", has);
        volume(ui, r(at, 214.0, 118.0, 190.0, 24.0), "rec-vol-mic", &mut st.mic_volume, has);
        level_bar(&p, r(at, 460.0, 126.0, 100.0, 8.0), mic);

        winui::label(&p, at.x, at.y + 188.0, "Sound quality", free);
        let list: Vec<String> = SOUND_RATES.iter().map(|b| format!("{b} kbps")).collect();
        if let Some(i) = super::dropdown(ui, "rec-rate", r(at, 150.0, 174.0, 130.0, 24.0), &format!("{} kbps", st.sound_rate), &list, free) {
            st.sound_rate = SOUND_RATES[i];
        }
        winui::checkbox(ui, at + vec2(0.0, 218.0), &mut st.save_tracks, "Also save the PC's sound and the microphone each in a WAV file", free);
    }

    fn image(&mut self, ui: &mut Ui, at: Pos2) {
        let p = ui.painter().clone();
        let c = winui::pal();
        let st = &mut self.rec.st;
        winui::label(&p, at.x, at.y + 14.0, "Save as", true);
        let kinds = [("png", "PNG (exact)"), ("jpg", "JPG (small)"), ("bmp", "BMP (large)")];
        let list: Vec<String> = kinds.iter().map(|k| k.1.to_owned()).collect();
        let shown = kinds.iter().find(|k| k.0 == st.shot_format).unwrap_or(&kinds[0]).1;
        if let Some(i) = super::dropdown(ui, "shot-format", r(at, 110.0, 0.0, 170.0, 24.0), shown, &list, true) {
            st.shot_format = kinds[i].0.into();
        }
        if st.shot_format == "jpg" {
            let q = [(95, "Best"), (90, "High"), (75, "Medium"), (50, "Small")];
            let list: Vec<String> = q.iter().map(|k| k.1.to_owned()).collect();
            let shown = q.iter().min_by_key(|k| st.shot_quality.abs_diff(k.0)).unwrap().1;
            if let Some(i) = super::dropdown(ui, "shot-quality", r(at, 290.0, 0.0, 110.0, 24.0), shown, &list, true) {
                st.shot_quality = q[i].0;
            }
        }
        winui::checkbox(ui, at + vec2(0.0, 44.0), &mut st.shot_mouse, "Show the pointer", true);
        winui::checkbox(ui, at + vec2(0.0, 72.0), &mut st.shot_copy, "Copy it too, to paste it anywhere", true);
        winui::label(&p, at.x, at.y + 120.0, "Repeat", true);
        let every = [0, 1, 2, 5, 10, 30, 60, 300];
        let list: Vec<String> = every.iter().map(|&s| if s == 0 { "No".into() } else if s < 60 { format!("Every {}", crate::util::count(s, "second")) } else { format!("Every {}", crate::util::count(s / 60, "minute")) }).collect();
        let shown = every.iter().position(|e| *e as u32 == st.shot_every).map_or(format!("{} seconds", st.shot_every), |i| list[i].clone());
        if let Some(i) = super::dropdown(ui, "shot-every", r(at, 110.0, 106.0, 170.0, 24.0), &shown, &list, true) {
            st.shot_every = every[i] as u32;
            self.rec.repeating = None;
        }
        if self.rec.st.shot_every > 0 {
            winui::text(&p, at.x, at.y + 160.0, "The screenshot button and its key then start and end it.", c.muted);
        }
    }
}

// ---- Controls of this window -----------------------------------------------------------------

fn tile(ui: &mut Ui, rc: Rect, icon: Icon, label: &str, on: bool, enabled: bool) -> egui::Response {
    let c = winui::pal();
    let resp = ui.interact(rc, ui.id().with(("mode", label)), if enabled { Sense::click() } else { Sense::hover() });
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let k = motion::press(ui.ctx(), resp.id, enabled && resp.is_pointer_button_down_on());
    motion::scaled(ui, rc.center(), k, |ui| {
        let p = ui.painter();
        p.rect_filled(rc, 8.0, if on { c.select } else { c.hover.gamma_multiply(hot) });
        winui::focus_ring(ui, &resp, rc, CornerRadius::same(8));
        let ink = if !enabled { c.disabled } else if on { c.accent } else { c.text };
        icon.plain(ink).paint_at(ui, Rect::from_center_size(pos2(rc.center().x, rc.min.y + 27.0), vec2(26.0, 26.0)));
        ui.painter().text(pos2(rc.center().x, rc.max.y - 14.0), Align2::CENTER_CENTER, label, winui::font(), if enabled { c.text } else { c.disabled });
    });
    resp
}

/// A level: quiet talk already shows, red is as loud as can be recorded.
fn level_bar(p: &egui::Painter, rc: Rect, l: f32) {
    let share = ((20.0 * l.max(1e-5).log10() + 50.0) / 50.0).clamp(0.0, 1.0);
    winui::bar(p, rc, 0.0, share, if l > 0.97 { winui::ERROR() } else { winui::SUCCESS() });
}

fn source(ui: &mut Ui, rc: Rect, icon: Icon, on: bool, level: Option<f32>, enabled: bool) -> egui::Response {
    let c = winui::pal();
    let resp = ui.interact(rc, ui.id().with(("source", rc.min.x as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let k = motion::press(ui.ctx(), resp.id, enabled && resp.is_pointer_button_down_on());
    motion::scaled(ui, rc.center(), k, |ui| {
        ui.painter().rect_filled(rc, 6.0, c.hover.gamma_multiply(hot));
        winui::focus_ring(ui, &resp, rc, CornerRadius::same(6));
        let ink = if on { c.accent } else if enabled { c.muted } else { c.disabled };
        icon.plain(ink).paint_at(ui, Rect::from_center_size(pos2(rc.center().x, rc.min.y + 21.0), vec2(20.0, 20.0)));
        if let Some(l) = level {
            level_bar(ui.painter(), Rect::from_min_size(pos2(rc.min.x + 7.0, rc.max.y - 11.0), vec2(rc.width() - 14.0, 4.0)), if on { l } else { 0.0 });
        }
    });
    resp
}

fn round(ui: &mut Ui, at: Pos2, radius: f32, icon: Icon, enabled: bool) -> egui::Response {
    let c = winui::pal();
    let rc = Rect::from_center_size(at, vec2(radius * 2.0, radius * 2.0));
    let resp = ui.interact(rc, ui.id().with(("round", at.x as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let k = motion::press(ui.ctx(), resp.id, enabled && resp.is_pointer_button_down_on());
    motion::scaled(ui, at, k, |ui| {
        ui.painter().circle_filled(at, radius, c.hover.gamma_multiply(hot));
        if resp.has_focus() {
            ui.painter().circle_stroke(at, radius, Stroke::new(1.5_f32, c.accent));
        }
        icon.plain(if enabled { c.text } else { c.disabled }).paint_at(ui, Rect::from_center_size(at, vec2(21.0, 21.0)));
    });
    resp
}

fn corner(ui: &mut Ui, id: &str, rc: Rect, at: &mut usize, on: bool) {
    let list: Vec<String> = CORNERS.iter().map(|c| c.to_string()).collect();
    *at = (*at).min(3);
    if let Some(i) = super::dropdown(ui, id, rc, CORNERS[*at], &list, on) {
        *at = i;
    }
}

/// A number typed, kept between `least` and `most`; what it counts after it.
fn number(ui: &mut Ui, rc: Rect, unit: &str, v: &mut u32, least: u32, most: u32, on: bool) {
    let id = egui::Id::new(("number", rc.min.x as i32, rc.min.y as i32));
    let mut s = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| if unit.is_empty() { format!("{v:02}") } else { v.to_string() });
    let w = if unit.is_empty() { 40.0 } else { 60.0 };
    let resp = winui::text_field(ui, Rect::from_min_size(rc.min, vec2(w, 24.0)), &mut s, id, on);
    winui::label(ui.painter(), rc.min.x + w + 8.0, rc.min.y + 14.0, unit, on);
    if resp.has_focus() {
        s.retain(|c| c.is_ascii_digit());
        s.truncate(7);
        if let Ok(n) = s.parse::<u32>() {
            *v = n.clamp(least, most);
        }
        ui.data_mut(|d| d.insert_temp(id, s));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

/// A slider from nothing to twice as loud, with a mark at as it is.
fn volume(ui: &mut Ui, rc: Rect, id: &str, v: &mut f32, on: bool) {
    let c = winui::pal();
    let resp = ui.interact(rc, ui.id().with(id), if on { Sense::click_and_drag() } else { Sense::hover() });
    if on && let Some(p) = resp.interact_pointer_pos() {
        *v = ((p.x - rc.min.x - 7.0) / (rc.width() - 14.0) * 2.0).clamp(0.0, 2.0);
        // As it is, easily found again.
        if (*v - 1.0).abs() < 0.05 {
            *v = 1.0;
        }
    }
    if resp.has_focus() {
        let d = ui.input(|i| i.key_pressed(egui::Key::ArrowRight) as i32 - i.key_pressed(egui::Key::ArrowLeft) as i32);
        *v = (*v + d as f32 * 0.05).clamp(0.0, 2.0);
    }
    let p = ui.painter();
    let y = rc.center().y;
    let (x1, x2) = (rc.min.x + 7.0, rc.max.x - 7.0);
    let x = x1 + (x2 - x1) * *v / 2.0;
    p.rect_filled(Rect::from_min_max(pos2(x1, y - 2.0), pos2(x2, y + 2.0)), 2.0, c.track);
    p.rect_filled(Rect::from_min_max(pos2(x1, y - 2.0), pos2(x, y + 2.0)), 2.0, if on { c.accent } else { c.disabled });
    p.circle_filled(pos2(x, y), if resp.hovered() || resp.dragged() { 7.0 } else { 6.0 }, if on { c.accent } else { c.disabled });
    if resp.has_focus() {
        p.circle_stroke(pos2(x, y), 9.0, Stroke::new(1.5_f32, c.accent));
    }
    winui::label(p, rc.max.x + 6.0, rc.min.y + 15.0, &format!("{:.0}%", *v * 100.0), on);
}
