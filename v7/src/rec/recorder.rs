//! What the recorder does, apart from how its window looks: choosing, counting down, recording,
//! screenshots, the shortcuts, recordings that end or begin by themselves.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::draw::Drawing;
use super::frame::{Command, Count, Frame, Kind, Shown};
use super::hotkeys::{Hotkey, Hotkeys};
use super::library::Library;
use super::paint::{self, Ink};
use super::pick::{Picked, Picker, Want, Win};
use super::screen::{self, Mode, Monitor, Region, Settings, StopAfter, Then};
use super::session::{self, Files, Session, State, Target};
use super::shot;
use super::sound::Sources;
use super::webcam::Camera;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Good,
    Bad,
}

/// The devices there are, looked at again and again off the UI thread.
#[derive(Clone, Default)]
pub struct Devices {
    pub speakers: Vec<String>,
    pub mics: Vec<String>,
    pub webcams: Vec<String>,
    pub windows: Vec<Win>,
    pub hevc: bool,
}

type Shot = Result<(Option<PathBuf>, bool), String>;

pub struct Recorder {
    pub st: Settings,
    saved_st: Settings,
    pub monitors: Vec<Monitor>,
    pub devices: Arc<Mutex<Devices>>,
    alive: Arc<()>,
    /// The window chosen to be recorded.
    pub window: Option<Win>,
    pub sources: Option<Arc<Sources>>,
    pub camera: Option<(String, Arc<Camera>)>,
    pub session: Option<Arc<Session>>,
    frame: Option<Frame>,
    /// The frame was closed by hand: not again until something is chosen.
    frame_off: bool,
    picker: Option<(Picker, bool)>,
    count: Option<(Count, Target)>,
    drawing: Option<Drawing>,
    keys: Option<Hotkeys>,
    /// A shortcut is being typed in the window: none works meanwhile.
    pub typing_key: bool,
    shots: (mpsc::Sender<Shot>, mpsc::Receiver<Shot>),
    /// Taking one every so often: when the next is due, and how many there are.
    pub repeating: Option<(Instant, u32)>,
    pub library: Library,
    pub status: (Tone, String),
    /// The last file made.
    pub saved: Option<PathBuf>,
    /// Windows shuts down then.
    pub shutdown: Option<Instant>,
    planned_day: Option<(u32, u32)>,
    looked: Instant,
    pub wake: Wake,
    /// For the window: hide it, bring it back, leave the program.
    pub asks: Vec<Ask>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Hide,
    Show,
    Exit,
}

fn local_time() -> (u32, u32) {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    (t.wDay as u32, t.wHour as u32 * 60 + t.wMinute as u32)
}

impl Recorder {
    pub fn new(wake: Wake) -> Recorder {
        let st = Settings::load();
        let devices: Arc<Mutex<Devices>> = Arc::default();
        let alive = Arc::new(());
        {
            let (d, a, w) = (devices.clone(), Arc::downgrade(&alive), wake.clone());
            let _ = std::thread::Builder::new().name("recorder devices".into()).spawn(move || {
                let hevc = super::encode::hardware_encoders().1.is_some();
                while a.strong_count() > 0 {
                    let (speakers, mics) = super::sound::devices();
                    let new = Devices { speakers, mics, webcams: super::webcam::webcams(), windows: super::pick::windows(), hevc };
                    *d.lock().unwrap() = new;
                    w();
                    std::thread::sleep(Duration::from_secs(3));
                }
            });
        }
        let mut me = Recorder {
            saved_st: st.clone(),
            st,
            monitors: screen::monitors(),
            devices,
            alive,
            window: None,
            sources: None,
            camera: None,
            session: None,
            frame: None,
            frame_off: false,
            picker: None,
            count: None,
            drawing: None,
            keys: None,
            typing_key: false,
            shots: mpsc::channel(),
            repeating: None,
            library: Library::default(),
            status: Default::default(),
            saved: None,
            shutdown: None,
            planned_day: None,
            looked: Instant::now(),
            wake,
            asks: Vec::new(),
        };
        let back = session::recover();
        if let Some(f) = back.first() {
            me.say(Tone::Good, format!("Rescued a recording that was cut off: {}", name(f)));
            me.saved = Some(f.clone());
        }
        me.list();
        me
    }

    fn list(&self) {
        let w = self.wake.clone();
        self.library.refresh(self.st.output_dir.clone(), move || w());
    }

    fn say(&mut self, tone: Tone, s: impl Into<String>) {
        self.status = (tone, s.into());
    }

    /// Recording, or about to.
    pub fn busy(&self) -> bool {
        self.session.is_some() || self.count.is_some()
    }

    pub fn counting(&self) -> bool {
        self.count.is_some()
    }

    pub fn drawing(&self) -> bool {
        self.drawing.is_some()
    }

    pub fn state(&self) -> Option<State> {
        self.session.as_ref().map(|s| s.state())
    }

    pub fn key_taken(&self, i: usize) -> bool {
        self.keys.as_ref().is_some_and(|k| k.is_taken(i))
    }

    fn keys_wanted(&self) -> [Hotkey; 4] {
        [self.st.key_record, self.st.key_pause, self.st.key_shot, self.st.key_draw]
    }

    fn screen_now(&self) -> Option<Monitor> {
        self.monitors.get(self.st.monitor).or(self.monitors.iter().find(|m| m.primary)).or(self.monitors.first()).copied()
    }

    /// "1280 × 720 at 100, 40"
    pub fn target_text(&self) -> String {
        let area = |r: Region| format!("{} × {}  at {}, {}", r.w, r.h, r.x, r.y);
        match self.st.mode {
            Mode::Area => self.st.region.map_or("No area chosen yet".into(), area),
            Mode::Screen if self.st.all_screens => area(screen::desktop()),
            Mode::Screen => self.screen_now().map_or("No screen".into(), |m| m.label()),
            Mode::Window => self.window.as_ref().map_or("No window chosen yet".into(), |w| w.title.clone()),
            Mode::Mouse => format!("{} × {}  around the pointer", self.st.mouse_size.0, self.st.mouse_size.1),
            Mode::Webcam => self.st.webcam.clone().unwrap_or("No webcam chosen yet".into()),
            Mode::Sound => match (self.st.system_audio, self.st.microphone.is_some()) {
                (true, true) => "System sound and microphone",
                (true, false) => "System sound",
                (false, true) => "Microphone",
                _ => "Turn on the speaker or the microphone above",
            }
            .into(),
        }
    }

    /// The size of what would be recorded now, before the resolution chosen; none while that isn't known.
    pub fn source_size(&self) -> Option<(i32, i32)> {
        let of = |r: Region| (r.w, r.h);
        match self.st.mode {
            Mode::Area => self.st.region.map(of),
            Mode::Screen if self.st.all_screens => Some(of(screen::desktop())),
            Mode::Screen => self.screen_now().map(|m| of(m.rect())),
            Mode::Window => self.window.as_ref().and_then(|w| super::capture::window_rect(w.hwnd)).map(of),
            Mode::Mouse => {
                let (x, y) = screen::pointer();
                let m = screen::screen_at(&self.monitors, x, y)?;
                Some((self.st.mouse_size.0.min(m.width), self.st.mouse_size.1.min(m.height)))
            }
            Mode::Webcam => self.camera.as_ref().and_then(|c| c.1.picture()).map(|(_, p)| (p.w as i32, p.h as i32)),
            Mode::Sound => None,
        }
    }

    pub fn set_mode(&mut self, m: Mode) {
        if self.busy() {
            return;
        }
        self.st.mode = m;
        self.frame_off = false;
        self.status = Default::default();
        self.saved = None;
        match m {
            // Every time, not only the first: the area used last is under "Used before", and stays
            // when the choice is called off.
            Mode::Area => self.pick(Want::Area, false),
            Mode::Window if self.window.is_none() => self.pick(Want::Window, false),
            _ => {}
        }
    }

    /// Choose on the screen; `go`: record right after.
    pub fn pick(&mut self, want: Want, go: bool) {
        if self.busy() || self.picker.is_some() {
            return;
        }
        self.frame = None;
        let w = self.wake.clone();
        self.picker = Some((Picker::start(want, Ink::of(crate::winui::ACCENT()), move || w()), go));
    }

    pub fn choose_window(&mut self, w: Win) {
        self.window = Some(w);
        self.st.mode = Mode::Window;
        self.frame_off = false;
    }

    pub fn set_area(&mut self, r: Region) {
        self.st.region = Some(screen::normalize(r, screen::desktop()));
        self.frame_off = false;
        if let Some(f) = &self.frame {
            let r = self.st.region.unwrap();
            f.change(|s| s.area = r);
        }
    }

    // ---- Recording ---------------------------------------------------------------------------

    /// The REC button and its shortcut: begin, or stop.
    pub fn toggle(&mut self) {
        if self.count.take().is_some() {
            return self.say(Tone::Plain, "Called off");
        }
        match &self.session {
            Some(s) => s.stop(),
            None => self.record(),
        }
    }

    pub fn pause(&mut self) {
        if let Some(s) = &self.session {
            match s.state() {
                State::Recording => s.pause(),
                State::Paused => s.resume(),
                _ => {}
            }
        }
    }

    pub fn record(&mut self) {
        if self.busy() || self.picker.is_some() {
            return;
        }
        self.saved = None;
        self.shutdown = None;
        self.monitors = screen::monitors();
        let target = match self.st.mode {
            Mode::Area => match self.st.region {
                Some(r) => Target::Area(screen::normalize(r, screen::desktop())),
                None => return self.pick(Want::Area, true),
            },
            Mode::Screen if self.st.all_screens => Target::Area(screen::desktop()),
            Mode::Screen => match self.screen_now() {
                Some(m) => Target::Area(m.rect()),
                None => return self.say(Tone::Bad, "No screen was found"),
            },
            Mode::Window => match &self.window {
                Some(w) if super::capture::window_rect(w.hwnd).is_some() => Target::Window(w.hwnd),
                Some(_) => {
                    self.window = None;
                    return self.say(Tone::Bad, "That window is closed or minimized: choose one that is open");
                }
                None => return self.pick(Want::Window, true),
            },
            Mode::Mouse => Target::Mouse(self.st.mouse_size.0, self.st.mouse_size.1),
            Mode::Webcam if self.st.webcam.is_none() => return self.say(Tone::Bad, "Choose a webcam first"),
            Mode::Webcam => Target::Webcam,
            Mode::Sound if !self.st.system_audio && self.st.microphone.is_none() => {
                return self.say(Tone::Bad, "Turn on the speaker or the microphone first");
            }
            Mode::Sound => Target::Sound,
        };
        if let Err(e) = std::fs::create_dir_all(&self.st.output_dir) {
            return self.say(Tone::Bad, format!("The folder for recordings can't be used: {e}"));
        }
        if session::free_space(&self.st.output_dir).is_some_and(|f| f < 300 << 20) {
            return self.say(Tone::Bad, "The disk is nearly full: make room, or choose another folder in General");
        }
        if self.st.countdown > 0 {
            let w = self.wake.clone();
            let place = match &target {
                Target::Area(r) => *r,
                Target::Window(h) => super::capture::window_rect(*h).unwrap_or_default(),
                _ => shot::here(),
            };
            self.count = Some((Count::start(place, self.st.countdown, move || w()), target));
            return;
        }
        self.begin(target);
    }

    fn begin(&mut self, target: Target) {
        self.follow_devices();
        let base = |prefix: &str, ext: &str| shot::unique(&self.st.output_dir.join(format!("{}.{ext}", crate::util::local_stamp(prefix))));
        let mut files = Files::default();
        let main = if target == Target::Sound {
            if self.st.sound_mp3 {
                files.mp3 = Some((base("Audio", "mp3"), self.st.sound_rate));
            }
            if self.st.sound_wav {
                files.wav = Some(base("Audio", "wav"));
            }
            files.mp3.as_ref().map(|m| m.0.clone()).or(files.wav.clone())
        } else {
            files.mp4 = Some(base("Recording", "mp4"));
            files.mp4.clone()
        };
        if self.st.save_tracks
            && let Some(m) = &main
        {
            let stem = m.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let beside = |what: &str| m.with_file_name(format!("{stem} ({what}).wav"));
            files.system_wav = self.st.system_audio.then(|| beside("system"));
            files.mic_wav = self.st.microphone.is_some().then(|| beside("microphone"));
        }
        if let Target::Area(r) = &target
            && self.st.mode == Mode::Area
        {
            self.st.used(*r);
        }
        let sources = self.sources.clone().unwrap_or_else(|| Arc::new(Sources::open(false, None, None)));
        let w = self.wake.clone();
        let camera = self.camera.as_ref().map(|c| c.1.clone());
        self.session = Some(Arc::new(Session::start(target.clone(), files, self.st.clone(), sources, camera, move || w())));
        self.status = Default::default();
        if self.st.hide_window && !matches!(target, Target::Webcam | Target::Sound) {
            self.asks.push(Ask::Hide);
        }
        self.save();
    }

    /// The recording has ended: its files, what went wrong, and what comes next.
    fn ended(&mut self, s: &Session, r: Result<Vec<PathBuf>, String>) {
        let ended = s.ended();
        let wanted = ended.as_ref().is_some_and(|e| e.0);
        match r {
            Ok(files) => {
                let f = files[0].clone();
                let what = match files.len() {
                    1 => name(&f),
                    n => format!("{} and {} more", name(&f), n - 1),
                };
                match &ended {
                    Some((_, why)) => self.say(if wanted { Tone::Good } else { Tone::Bad }, format!("{why}. Saved: {what}")),
                    None => self.say(Tone::Good, format!("Saved: {what}")),
                }
                self.saved = Some(f);
            }
            Err(e) => self.say(Tone::Bad, e),
        }
        self.list();
        self.asks.push(Ask::Show);
        if wanted {
            match self.st.then {
                Then::Nothing => {}
                Then::Again => self.record(),
                Then::Exit => self.asks.push(Ask::Exit),
                Then::ShutDown => self.shutdown = Some(Instant::now() + Duration::from_secs(60)),
            }
        }
    }

    // ---- Screenshots -------------------------------------------------------------------------

    /// The camera button and its shortcut.
    pub fn shoot(&mut self) {
        if self.repeating.take().is_some() {
            return self.say(Tone::Plain, "No more screenshots are taken");
        }
        if self.st.shot_every > 0 {
            self.repeating = Some((Instant::now(), 0));
            return;
        }
        self.shoot_one();
    }

    fn shoot_one(&mut self) {
        let what = match self.st.mode {
            Mode::Area => self.frame.as_ref().map(Frame::area).or(self.st.region).map(shot::What::Area),
            Mode::Screen if self.st.all_screens => Some(shot::What::Area(screen::desktop())),
            Mode::Screen => self.screen_now().map(|m| shot::What::Area(m.rect())),
            Mode::Window => self.window.as_ref().filter(|w| super::capture::window_rect(w.hwnd).is_some()).map(|w| shot::What::Window(w.hwnd)),
            Mode::Mouse => {
                let (w, h) = self.st.mouse_size;
                let (x, y) = screen::pointer();
                Some(shot::What::Area(Region { x: x - w / 2, y: y - h / 2, w, h }.moved_into(shot::here())))
            }
            _ => None,
        }
        .unwrap_or_else(|| shot::What::Area(shot::here()));
        let (st, tx, wake) = (self.st.clone(), self.shots.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let go = || -> Shot {
                let c = shot::take(what, st.shot_mouse)?;
                let copied = st.shot_copy && shot::copy(&c);
                Ok((Some(shot::save(&c, &st)?), copied))
            };
            let _ = tx.send(go());
            wake();
        });
    }

    // ---- Drawing -----------------------------------------------------------------------------

    pub fn draw(&mut self) {
        if self.drawing.take().is_none() {
            let on = match self.st.mode {
                Mode::Area => self.st.region.and_then(|r| screen::screen_at(&self.monitors, r.center().0, r.center().1)).map(|m| m.rect()),
                Mode::Screen => self.screen_now().map(|m| m.rect()),
                _ => None,
            }
            .unwrap_or_else(shot::here);
            let w = self.wake.clone();
            self.drawing = Some(Drawing::start(on, crate::winui::pal(), move || w()));
        }
    }

    // ---- Every frame -------------------------------------------------------------------------

    fn follow_devices(&mut self) {
        let st = &self.st;
        let (speaker, mic) = (st.speaker.as_deref(), st.microphone.as_deref());
        if self.session.is_none() && !self.sources.as_ref().is_some_and(|s| s.is_for(st.system_audio, speaker, mic)) {
            self.sources = Some(Arc::new(Sources::open(st.system_audio, speaker, mic)));
        }
        if let Some(s) = &self.sources {
            if let Some(a) = &s.system {
                a.set_volume(st.system_volume);
            }
            if let Some(a) = &s.mic {
                a.set_volume(st.mic_volume);
            }
        }
        if self.session.is_some() {
            return;
        }
        // The webcam only while it is used: its light tells that it is on.
        let cam = st.webcam.clone().filter(|_| st.mode == Mode::Webcam || st.webcam_over && st.mode != Mode::Sound);
        if self.camera.as_ref().map(|c| &c.0) != cam.as_ref() {
            self.camera = cam.map(|n| (n.clone(), Arc::new(Camera::open(&n))));
        }
    }

    fn follow_frame(&mut self) {
        let hidden = self.picker.is_some() || self.frame_off && !self.busy();
        let (kind, area) = match self.st.mode {
            _ if hidden => (None, None),
            Mode::Area => (Some(Kind::Area), self.st.region),
            Mode::Screen => (Some(Kind::Bar), self.screen_now().map(|m| m.rect())),
            Mode::Mouse => (Some(Kind::Bar), self.monitors.iter().find(|m| m.primary).map(|m| m.rect())),
            Mode::Window => (self.window.as_ref().map(|w| Kind::Window(w.hwnd)), self.window.as_ref().and_then(|w| super::capture::window_rect(w.hwnd))),
            Mode::Webcam | Mode::Sound => (None, None),
        };
        let (Some(kind), Some(area)) = (kind, area) else {
            self.frame = None;
            return;
        };
        let name = match self.st.mode {
            Mode::Window => self.window.as_ref().map(|w| w.title.clone()).unwrap_or_default(),
            Mode::Mouse => format!("Mouse {} × {}", self.st.mouse_size.0, self.st.mouse_size.1),
            _ if self.st.all_screens => "All screens".into(),
            _ => format!("Screen {}", self.screen_now().map_or(1, |m| m.index + 1)),
        };
        let shown = Shown {
            kind,
            area,
            name,
            recent: self.st.recent.clone(),
            session: self.session.clone(),
            sources: self.sources.clone(),
            drawing: self.drawing.is_some(),
            can_draw: self.st.mode != Mode::Window,
            hidden: false,
            count: self.count.as_ref().map(|_| self.st.countdown),
            key: if self.key_taken(0) || self.st.key_record.key == 0 { String::new() } else { format!("{}: {}", if self.session.is_some() { "Stop" } else { "Record" }, self.st.key_record.label()) },
            look: crate::winui::pal(),
        };
        match &self.frame {
            Some(f) => f.change(|s| {
                // An area moved by hand: the frame knows first.
                let area = if kind == Kind::Area && s.kind == Kind::Area { s.area } else { shown.area };
                *s = Shown { area, ..shown };
            }),
            None => {
                let w = self.wake.clone();
                self.frame = Some(Frame::show(shown, move || w()));
            }
        }
    }

    pub fn tick(&mut self) {
        // The shortcuts.
        let want = self.keys_wanted();
        if self.typing_key {
            self.keys = None;
        } else if !self.keys.as_ref().is_some_and(|k| k.is_for(&want)) {
            self.keys = None;
            let w = self.wake.clone();
            self.keys = Some(Hotkeys::register(&want, move || w()));
        }
        while let Some(k) = self.keys.as_ref().and_then(Hotkeys::pressed) {
            match k {
                0 => self.toggle(),
                1 => self.pause(),
                2 => self.shoot(),
                _ => self.draw(),
            }
        }
        // An area or a window chosen on the screen.
        if let Some((p, go)) = &self.picker
            && let Some(a) = p.answer()
        {
            let go = *go;
            self.picker = None;
            let chosen = a.is_some();
            match a {
                Some(Picked::Area(r)) => {
                    self.st.mode = Mode::Area;
                    self.set_area(r);
                    self.st.used(r);
                }
                Some(Picked::Window(w)) => self.choose_window(w),
                None => {}
            }
            if go && chosen {
                self.record();
            }
        }
        // The bar's buttons.
        while let Some(c) = self.frame.as_ref().and_then(Frame::command) {
            match c {
                Command::Record => self.record(),
                Command::Stop => {}
                Command::Shot => self.shoot(),
                Command::Draw => self.draw(),
                Command::Close => self.frame_off = true,
                Command::Pick => self.pick(Want::Area, false),
                Command::Mode(Mode::Window) => {
                    self.st.mode = Mode::Window;
                    self.pick(Want::Window, false);
                }
                Command::Mode(m) => {
                    self.set_mode(m);
                    if matches!(m, Mode::Webcam | Mode::Sound) {
                        self.asks.push(Ask::Show);
                    }
                }
                Command::Window => self.asks.push(Ask::Show),
                Command::Area(r) => self.st.region = Some(r),
            }
        }
        if self.count.as_ref().is_some_and(|c| c.0.done()) {
            let (_, target) = self.count.take().unwrap();
            self.begin(target);
        }
        if let Some(s) = self.session.clone()
            && s.state() == State::Done
            && let Some(r) = s.finished()
        {
            self.session = None;
            self.ended(&s, r);
        }
        if self.drawing.as_ref().is_some_and(Drawing::closed) {
            self.drawing = None;
        }
        while let Ok(r) = self.shots.1.try_recv() {
            match r {
                Ok((file, copied)) => {
                    let n = file.as_ref().map(|f| name(f)).unwrap_or_default();
                    self.say(Tone::Good, format!("Screenshot saved{}: {n}", if copied { " and copied" } else { "" }));
                    self.saved = file;
                    if let Some(r) = &mut self.repeating {
                        r.1 += 1;
                    }
                    self.list();
                }
                Err(e) => {
                    self.repeating = None;
                    self.say(Tone::Bad, e);
                }
            }
        }
        if let Some((at, n)) = self.repeating
            && Instant::now() >= at
        {
            self.repeating = Some((Instant::now() + Duration::from_secs(self.st.shot_every.max(1) as u64), n));
            self.shoot_one();
        }
        if self.shutdown.is_some_and(|t| Instant::now() >= t) {
            self.shutdown = None;
            crate::util::log("recorder: shutting Windows down, as set");
            let _ = crate::engine::tools::command(std::path::Path::new("shutdown.exe")).args(["/s", "/t", "5"]).spawn();
        }
        self.planned();
        if self.looked.elapsed() > Duration::from_secs(2) {
            self.looked = Instant::now();
            if self.session.is_none() {
                self.monitors = screen::monitors();
            }
            if self.st != self.saved_st {
                self.save();
            }
            // A window closed since.
            if self.session.is_none() && self.window.as_ref().is_some_and(|w| super::capture::window_rect(w.hwnd).is_none()) {
                self.window = None;
            }
        }
        self.follow_devices();
        self.follow_frame();
    }

    /// The recording that begins by itself at the time set.
    fn planned(&mut self) {
        let (day, minute) = local_time();
        if !self.st.planned || minute != self.st.planned_at || self.planned_day == Some((day, minute)) || self.busy() {
            return;
        }
        self.planned_day = Some((day, minute));
        if !self.st.planned_daily {
            self.st.planned = false;
        }
        let (kept, minutes) = ((self.st.stop_after, self.st.stop_minutes), self.st.planned_minutes);
        (self.st.stop_after, self.st.stop_minutes) = (StopAfter::Minutes, minutes);
        // Without a count: it began when it was to.
        let count = std::mem::take(&mut self.st.countdown);
        self.record();
        ((self.st.stop_after, self.st.stop_minutes), self.st.countdown) = (kept, count);
        self.save();
    }

    pub fn save(&mut self) {
        self.st.save();
        self.saved_st = self.st.clone();
    }

    /// The app is quitting, or the window closing: what is recorded is saved first.
    pub fn finish(&mut self) {
        self.count = None;
        if let Some(s) = self.session.take() {
            s.stop_and_wait(Duration::from_secs(30));
        }
        self.save();
    }

    pub fn levels(&self) -> (f32, f32) {
        self.sources.as_ref().map_or((0.0, 0.0), |s| s.levels())
    }

    pub fn problem(&self) -> Option<String> {
        self.sources.as_ref().and_then(|s| s.problem()).or_else(|| self.camera.as_ref().and_then(|c| c.1.problem()))
    }

    pub fn keep_out(&self, title: &str) {
        paint::keep_out(title, self.session.is_some());
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = &self.alive;
        self.finish();
    }
}

pub fn name(p: &std::path::Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
