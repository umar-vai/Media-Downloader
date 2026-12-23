//! One recording, on threads of its own: nothing the app's windows do holds it up, and it ends
//! properly however it ends (Stop, the disk full, its window closed, the encoder failing).
//!
//! Pictures and sound go into one file as they come, with the pauses left out of the clock; so
//! Pause and Resume are instant, and the file is ready a moment after Stop.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::capture::{self, Desktop, Pointer};
use super::compose::{self, Canvas};
use super::encode::{self, Encoder, Picture, Sound, Video};
use super::screen::{self, Region, Settings, StopAfter};
use super::sound::{self, Limiter, RATE, Sources, Wav, now};
use super::webcam::{self, Camera};

const SECOND: i64 = 10_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Area(Region),
    Window(isize),
    /// An area this large around the pointer.
    Mouse(i32, i32),
    Webcam,
    Sound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Recording,
    Paused,
    Saving,
    Done,
}

/// Which files a recording makes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    pub mp4: Option<PathBuf>,
    pub m4a: Option<PathBuf>,
    pub mp3: Option<(PathBuf, u32)>,
    pub wav: Option<PathBuf>,
    /// Each source alone.
    pub system_wav: Option<PathBuf>,
    pub mic_wav: Option<PathBuf>,
}

impl Files {
    fn all(&self) -> Vec<PathBuf> {
        [&self.mp4, &self.m4a, &self.mp3.as_ref().map(|m| m.0.clone()), &self.wav, &self.system_wav, &self.mic_wav].into_iter().flatten().cloned().collect()
    }
}

/// The recording's clock: real time, less the pauses.
#[derive(Clone, Debug, Default)]
struct Clock {
    zero: Option<i64>,
    pauses: Vec<(i64, Option<i64>)>,
    end: Option<i64>,
}

impl Clock {
    /// Where in the recording the moment `at` is; `None` before it began and in a pause.
    fn media(&self, at: i64) -> Option<i64> {
        let mut m = at - self.zero.filter(|z| at >= *z)?;
        for &(from, to) in &self.pauses {
            match to {
                _ if at < from => {}
                Some(to) if at >= to => m -= to - from,
                _ => return None,
            }
        }
        Some(m)
    }

    fn length(&self, now: i64) -> i64 {
        let at = self.end.unwrap_or(now);
        match self.pauses.last() {
            Some((from, None)) => self.media(from - 1).map_or(0, |m| m + 1),
            _ => self.media(at).unwrap_or(0),
        }
    }

    fn pause(&mut self, now: i64) {
        if self.end.is_none() && self.pauses.last().is_none_or(|p| p.1.is_some()) {
            self.pauses.push((now.max(self.zero.unwrap_or(now) + 1), None));
        }
    }

    fn resume(&mut self, now: i64) {
        if let Some((from, to @ None)) = self.pauses.last_mut() {
            *to = Some(now.max(*from));
        }
    }

    fn paused(&self) -> bool {
        self.pauses.last().is_some_and(|p| p.1.is_none())
    }

    /// The end is where a pause began, if it is stopped in one.
    fn stop(&mut self, now: i64) {
        if self.end.is_none() {
            self.end = Some(match self.pauses.last() {
                Some((from, None)) => *from,
                _ => now,
            });
        }
    }
}

struct Shared {
    state: AtomicU8,
    clock: Mutex<Clock>,
    area: Mutex<Region>,
    bytes: AtomicU64,
    /// When something was last heard ([`now`]).
    loud: AtomicI64,
    quit: AtomicBool,
    /// Why it ended by itself: true when that was wanted (the time was up).
    ended: Mutex<Option<(bool, String)>>,
    result: Mutex<Option<Result<Vec<PathBuf>, String>>>,
    encoder: Mutex<String>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn set(&self, s: State) {
        self.state.store(s as u8, Ordering::SeqCst);
        (self.wake)();
    }

    fn stopping(&self) -> bool {
        self.quit.load(Ordering::SeqCst)
    }

    fn stop(&self) {
        self.clock.lock().unwrap().stop(now());
        self.quit.store(true, Ordering::SeqCst);
        (self.wake)();
    }

    fn end(&self, wanted: bool, why: impl Into<String>) {
        let why = why.into();
        crate::util::log(&format!("recorder: ended: {why}"));
        self.ended.lock().unwrap().get_or_insert((wanted, why));
        self.stop();
    }
}

pub struct Session {
    shared: Arc<Shared>,
    pub target: Target,
}

impl Session {
    /// Begin; what goes wrong is told by [`finished`](Session::finished).
    pub fn start(target: Target, files: Files, settings: Settings, sources: Arc<Sources>, camera: Option<Arc<Camera>>, wake: impl Fn() + Send + Sync + 'static) -> Session {
        let shared = Arc::new(Shared {
            state: AtomicU8::new(State::Starting as u8),
            clock: Mutex::default(),
            area: Mutex::new(if let Target::Area(r) = target { r } else { Region::default() }),
            bytes: AtomicU64::new(0),
            loud: AtomicI64::new(0),
            quit: AtomicBool::new(false),
            ended: Mutex::new(None),
            result: Mutex::new(None),
            encoder: Mutex::default(),
            wake: Box::new(wake),
        });
        let (s, t) = (shared.clone(), target.clone());
        let work = move || {
            encode::start_media();
            // Neither the PC nor its screen goes to sleep until this thread ends.
            unsafe {
                use windows_sys::Win32::System::Power::*;
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
            }
            let note = Note::of(&files.all());
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&t, &files, &settings, &sources, camera, &s)))
                .unwrap_or_else(|_| Err("The recorder failed; what was recorded is kept".into()));
            sources.end();
            s.set(State::Saving);
            let r = save(&files, made);
            drop(note);
            *s.result.lock().unwrap() = Some(r);
            s.set(State::Done);
        };
        if let Err(e) = std::thread::Builder::new().name("recorder".into()).spawn(work) {
            *shared.result.lock().unwrap() = Some(Err(e.to_string()));
            shared.set(State::Done);
        }
        Session { shared, target }
    }

    pub fn state(&self) -> State {
        match self.shared.state.load(Ordering::SeqCst) {
            0 => State::Starting,
            3 => State::Saving,
            4 => State::Done,
            _ if self.shared.stopping() => State::Saving,
            _ if self.shared.clock.lock().unwrap().paused() => State::Paused,
            _ => State::Recording,
        }
    }

    pub fn pause(&self) {
        self.shared.clock.lock().unwrap().pause(now());
    }

    pub fn resume(&self) {
        let mut c = self.shared.clock.lock().unwrap();
        c.resume(now());
        self.shared.loud.store(now(), Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.shared.stop();
    }

    /// Record there from now on (an area moved while it is recorded; its size stays).
    pub fn move_to(&self, r: Region) {
        let mut a = self.shared.area.lock().unwrap();
        (a.x, a.y) = (r.x, r.y);
    }

    /// The part of the desktop being recorded now.
    pub fn area(&self) -> Region {
        *self.shared.area.lock().unwrap()
    }

    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.shared.clock.lock().unwrap().length(now()).max(0) as u64 * 100)
    }

    pub fn bytes(&self) -> u64 {
        self.shared.bytes.load(Ordering::Relaxed)
    }

    /// Why it ended by itself, and whether that was asked for.
    pub fn ended(&self) -> Option<(bool, String)> {
        self.shared.ended.lock().unwrap().clone()
    }

    /// "H.264, graphics card"
    pub fn encoder(&self) -> String {
        self.shared.encoder.lock().unwrap().clone()
    }

    /// The files, once they are whole.
    pub fn finished(&self) -> Option<Result<Vec<PathBuf>, String>> {
        self.shared.result.lock().unwrap().clone()
    }

    /// Stop and wait until it is saved (the app is quitting).
    pub fn stop_and_wait(&self, most: Duration) {
        self.stop();
        let until = Instant::now() + most;
        while self.finished().is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

// ---- After a crash ---------------------------------------------------------------------------

/// This run of the app, in its notes' names: those of others are left over from a crash.
fn run_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| crate::util::random_hex(4))
}

/// While it is recorded, a recording's files are noted down; gone when it is saved.
struct Note(PathBuf);

impl Note {
    fn of(files: &[PathBuf]) -> Note {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = crate::paths::data_dir().join(format!("recording-{}-{}.json", run_id(), N.fetch_add(1, Ordering::Relaxed)));
        if let Ok(b) = serde_json::to_vec(files) {
            let _ = std::fs::write(&p, b);
        }
        Note(p)
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Recordings the app didn't get to finish the last time it ran (it crashed, the power went),
/// repaired.
pub fn recover() -> Vec<PathBuf> {
    let own = format!("recording-{}-", run_id());
    let mut all = Vec::new();
    for e in std::fs::read_dir(crate::paths::data_dir()).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with("recording-") || !n.ends_with(".json") || n.starts_with(&own) {
            continue;
        }
        let files = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok()).unwrap_or_default();
        let _ = std::fs::remove_file(e.path());
        let mended: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file()).filter(|f| mend(f)).collect();
        crate::util::log(&format!("recorder: recovered {mended:?}"));
        all.extend(mended);
    }
    all
}

/// A file left by a crash. What can't be mended is let be, for other programs to try, unless it
/// is all but empty.
fn mend(f: &Path) -> bool {
    let empty = f.metadata().is_ok_and(|m| m.len() < 4096);
    let good = match f.extension().and_then(|e| e.to_str()) {
        Some("mp4" | "m4a") => super::mp4::finish(f).unwrap_or(false),
        _ => !empty,
    };
    if !good && empty {
        let _ = std::fs::remove_file(f);
    }
    good
}

/// Finish a file; false (and gone) when there is nothing in it.
fn keep(f: &Path) -> Result<bool, String> {
    let good = match f.extension().and_then(|e| e.to_str()) {
        Some("mp4" | "m4a") => super::mp4::finish(f)?,
        Some("wav") => f.metadata().is_ok_and(|m| m.len() > 44),
        _ => f.metadata().is_ok_and(|m| m.len() > 0),
    };
    if !good {
        let _ = std::fs::remove_file(f);
    }
    Ok(good)
}

fn save(files: &Files, made: Result<Vec<PathBuf>, String>) -> Result<Vec<PathBuf>, String> {
    let (list, trouble) = match made {
        Ok(more) => {
            let mut l = files.all();
            l.extend(more.into_iter().filter(|m| !files.all().contains(m)));
            (l, None)
        }
        Err(e) => (files.all(), Some(e)),
    };
    let mut kept = Vec::new();
    let mut why = trouble;
    for f in list.into_iter().filter(|f| f.is_file()) {
        match keep(&f) {
            Ok(true) => kept.push(f),
            Ok(false) => {}
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    if kept.is_empty() { Err(why.unwrap_or_else(|| "Nothing was recorded".into())) } else { Ok(kept) }
}

// ---- Sound -----------------------------------------------------------------------------------

/// Where the mixed sound goes.
struct Outlets {
    encoders: Vec<Arc<Encoder>>,
    mix: Option<Wav>,
    alone: [Option<Wav>; 2],
}

/// How long a block may take from being heard to being written: Bluetooth is slow.
const LATE: i64 = RATE / 4;
const BLOCK: usize = 480;

fn sound(shared: &Shared, sources: &Sources, mut out: Outlets) -> Result<Vec<PathBuf>, String> {
    let mut limiter = Limiter::default();
    let mut mix = vec![[0f32; 2]; BLOCK];
    let mut alone = [Vec::new(), Vec::new()];
    let mut pcm = Vec::new();
    let (mut read, mut written) = (0i64, 0i64);
    let index = |t: i64| (t as i128 * RATE as i128 / SECOND as i128) as i64;
    loop {
        let clock = shared.clock.lock().unwrap().clone();
        let zero = clock.zero.unwrap();
        let mut limit = index(now() - zero) - LATE;
        let last = clock.end.map(|e| index(e - zero));
        if let Some(l) = last {
            limit = limit.min(l + BLOCK as i64 - 1);
        }
        while read + BLOCK as i64 <= limit {
            sources.take(read, &mut mix, &mut alone);
            let at = zero + (read as i128 * SECOND as i128 / RATE as i128) as i64;
            if mix.iter().flatten().any(|s| s.abs() > 0.004) {
                shared.loud.fetch_max(at, Ordering::Relaxed);
            }
            read += BLOCK as i64;
            let Some(m) = clock.media(at) else { continue };
            // A pause begins and ends inside a block: a block more or less keeps it in step.
            let off = index(m) - written;
            if off < -(BLOCK as i64) {
                continue;
            }
            for _ in 0..1 + (off / BLOCK as i64).clamp(0, 10) {
                let more = written < index(m) - BLOCK as i64;
                let mut one = if more { vec![[0.0; 2]; BLOCK] } else { mix.clone() };
                limiter.run(&mut one);
                sound::to_pcm(&one, &mut pcm);
                let t = (written as i128 * SECOND as i128 / RATE as i128) as i64;
                for e in &out.encoders {
                    e.write_sound(&pcm, t)?;
                }
                let disk = |e: std::io::Error| format!("Writing the sound: {e}");
                if let Some(w) = &mut out.mix {
                    w.write(&pcm).map_err(disk)?;
                }
                for (w, s) in out.alone.iter_mut().zip(&alone) {
                    let Some(w) = w else { continue };
                    if more || s.is_empty() {
                        pcm.fill(0);
                    } else {
                        sound::to_pcm(s, &mut pcm);
                    }
                    w.write(&pcm).map_err(disk)?;
                }
                written += BLOCK as i64;
                if !more {
                    break;
                }
            }
        }
        if last.is_some_and(|l| read + BLOCK as i64 > l + BLOCK as i64 - 1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let mut files = Vec::new();
    for w in out.mix.into_iter().chain(out.alone.into_iter().flatten()) {
        files.extend(w.finish().map_err(|e| e.to_string())?);
    }
    Ok(files)
}

// ---- Pictures --------------------------------------------------------------------------------

/// The part of the desktop around the pointer: it glides after it, and stays on its screen.
fn follow_pointer(now: Region, list: &[screen::Monitor], (px, py): (i32, i32)) -> Region {
    let Some(m) = screen::screen_at(list, px, py) else { return now };
    let want = Region { x: px - now.w / 2, y: py - now.h / 2, ..now }.moved_into(m.rect());
    if !m.rect().contains(now.x, now.y) {
        return want;
    }
    let step = |a: i32, b: i32| {
        let d = b - a;
        if d.abs() <= 3 { b } else { a + (d as f32 * 0.3).round() as i32 }
    };
    Region { x: step(now.x, want.x), y: step(now.y, want.y), ..now }
}

enum Eye {
    Desktop(Box<Desktop>),
    Window(Box<capture::Window>),
    Webcam,
}

struct Click {
    at: (i32, i32),
    since: Instant,
    right: bool,
    held: bool,
}

const RING: Duration = Duration::from_millis(400);
/// Blue, green, red: the left button red, the right one blue, the light under the pointer yellow.
const LEFT: [u8; 3] = [60, 70, 235];
const RIGHT: [u8; 3] = [235, 130, 40];
const LIGHT: [u8; 3] = [40, 220, 255];

#[derive(Default)]
struct Mouse {
    pointer: Pointer,
    clicks: Vec<Click>,
}

fn down(right: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    unsafe {
        let key = if right != (GetSystemMetrics(SM_SWAPBUTTON) != 0) { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(key as i32) < 0
    }
}

/// An image or text laid in a corner.
struct Badge {
    image: Canvas,
    corner: usize,
    alpha: f32,
}

fn corner(which: usize, (w, h): (usize, usize), (bw, bh): (usize, usize)) -> (i32, i32) {
    let gap = (w.min(h) as i32 / 50).max(6);
    let (right, bottom) = (which % 2 == 0, which < 2);
    (if right { w as i32 - bw as i32 - gap } else { gap }, if bottom { h as i32 - bh as i32 - gap } else { gap })
}

fn badges(s: &Settings, w: usize, h: usize) -> Vec<Badge> {
    let mut out = Vec::new();
    if let Some(img) = s.logo.as_ref().and_then(|p| image::open(p).map_err(|e| crate::util::log(&format!("recorder: logo: {e}"))).ok()) {
        let mut img = img.to_rgba8();
        // No larger than a quarter of the picture.
        let (mw, mh) = ((w / 4).max(16), (h / 4).max(16));
        if img.width() as usize > mw || img.height() as usize > mh {
            let (nw, nh) = compose::inside(img.width() as usize, img.height() as usize, mw, mh);
            img = image::imageops::resize(&img, nw as u32, nh as u32, image::imageops::FilterType::Triangle);
        }
        let mut px = img.clone().into_raw();
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            let q = |v: u8| (v as u32 * a / 255) as u8;
            (p[0], p[1], p[2]) = (q(p[2]), q(p[1]), q(p[0]));
        }
        out.push(Badge { image: Canvas { w: img.width() as usize, h: img.height() as usize, px }, corner: s.logo_corner, alpha: s.logo_opacity as f32 / 100.0 });
    }
    let text = s.label.trim();
    if !text.is_empty() {
        out.push(Badge { image: super::paint::label(text, (h as i32 / 30).clamp(14, 60)), corner: s.label_corner, alpha: 1.0 });
    }
    out
}

fn run(target: &Target, files: &Files, st: &Settings, sources: &Arc<Sources>, camera: Option<Arc<Camera>>, shared: &Arc<Shared>) -> Result<Vec<PathBuf>, String> {
    let wav = |p: &Option<PathBuf>| p.as_ref().map(|p| Wav::create(p)).transpose().map_err(|e| format!("The file can't be made: {e}"));
    let heard = sources.all().next().is_some();
    let mut encoders = Vec::new();
    if let Some((p, rate)) = &files.mp3 {
        encoders.push(Arc::new(Encoder::create(p, None, Some(Sound::Mp3(*rate)))?));
    }
    if let Some(p) = &files.m4a {
        encoders.push(Arc::new(Encoder::create(p, None, Some(Sound::Aac(st.sound_rate)))?));
    }
    let extra = |encoders: Vec<Arc<Encoder>>| -> Result<Outlets, String> { Ok(Outlets { encoders, mix: wav(&files.wav)?, alone: [wav(&files.system_wav)?, wav(&files.mic_wav)?] }) };

    let Some(path) = &files.mp4 else {
        // Sound only.
        let out = extra(encoders.clone())?;
        begin(shared, sources);
        let more = std::thread::scope(|s| {
            let t = s.spawn(|| {
                encode::start_media();
                let r = sound(shared, sources, out);
                if let Err(e) = &r {
                    shared.end(false, e.clone());
                }
                r
            });
            while !shared.stopping() {
                watch(shared, st, files);
                std::thread::sleep(Duration::from_millis(100));
            }
            t.join().unwrap_or_else(|_| Err("The sound writer stopped unexpectedly".into()))
        });
        for e in encoders {
            if let Ok(e) = Arc::try_unwrap(e).map_err(|_| ()) {
                e.finish()?;
            }
        }
        return more;
    };

    // The eye, and the first picture.
    let mut base = Canvas::default();
    let mut eye = match target {
        Target::Window(h) => {
            let w = capture::Window::open(*h)?;
            let (ww, wh) = w.size().ok_or("The window is closed or minimized")?;
            base.fit(screen::even(ww) as usize, screen::even(wh) as usize);
            w.show(&mut base);
            Eye::Window(Box::new(w))
        }
        Target::Webcam => {
            let cam = camera.as_ref().ok_or("Choose a webcam first")?;
            let until = Instant::now() + Duration::from_secs(8);
            let first = loop {
                if let Some((_, p)) = cam.picture() {
                    break p;
                }
                if let Some(e) = cam.problem() {
                    return Err(e);
                }
                if shared.stopping() || Instant::now() > until {
                    return Err("The webcam sent no picture".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            base.fit(screen::even(first.w as i32) as usize, screen::even(first.h as i32) as usize);
            compose::letterbox(&first, &mut base);
            Eye::Webcam
        }
        _ => {
            let mut d = Desktop::new();
            if let Target::Mouse(w, h) = target {
                let (x, y) = screen::pointer();
                let screens = screen::monitors();
                let m = screen::screen_at(&screens, x, y).ok_or("No screen was found")?.rect();
                let r = Region { x: x - w / 2, y: y - h / 2, w: screen::even((*w).min(m.w)), h: screen::even((*h).min(m.h)) }.moved_into(m);
                *shared.area.lock().unwrap() = r;
            }
            let area = *shared.area.lock().unwrap();
            if area.w < 16 || area.h < 16 {
                return Err("The area is too small to record".into());
            }
            d.grab(area, &mut base);
            Eye::Desktop(Box::new(d))
        }
    };
    let size = screen::output_size(base.w as i32, base.h as i32, st.height);
    let hd = encode::is_hd(size.0 as u32, size.1 as u32);

    // The encoder: the graphics card's first, what it can't do Windows' own does.
    let video = |hevc, hardware| Video { w: size.0 as u32, h: size.1 as u32, fps: st.fps, bitrate: encode::bitrate(size.0 as u32, size.1 as u32, st.fps, st.level, hevc), hevc, hardware };
    let mut tries = Vec::new();
    if st.hevc {
        tries.push(video(true, !st.no_gpu));
    }
    if !st.no_gpu {
        tries.push(video(false, true));
    }
    tries.push(video(false, false));
    let mut trouble = String::new();
    let marks = badges(st, base.w, base.h);
    for v in tries {
        let with_sound = heard.then_some(Sound::Aac(st.sound_rate));
        let e = match Encoder::create(path, Some(v), with_sound) {
            Ok(e) => Arc::new(e),
            Err(e) => {
                crate::util::log(&format!("recorder: {v:?}: {e}"));
                trouble = e;
                continue;
            }
        };
        *shared.encoder.lock().unwrap() = format!("{}, {}", if v.hevc { "H.265" } else { "H.264" }, if v.hardware { "graphics card" } else { "processor" });
        let out = extra([vec![e.clone()], encoders.clone()].concat())?;
        begin(shared, sources);
        let (seen, more) = std::thread::scope(|s| {
            let t = heard.then(|| {
                s.spawn(|| {
                    encode::start_media();
                    let r = sound(shared, sources, out);
                    if r.is_err() {
                        shared.stop();
                    }
                    r
                })
            });
            let seen = pictures(&mut eye, &mut base, (size, hd), st, &marks, camera.as_deref(), &e, shared, files, target);
            if seen.is_err() {
                shared.stop();
            }
            let more = t.map_or(Ok(Vec::new()), |t| t.join().unwrap_or_else(|_| Err("The sound writer stopped unexpectedly".into())));
            (seen, more)
        });
        let long = shared.clock.lock().unwrap().length(now());
        let done = Arc::try_unwrap(e).map_err(|_| "The file is still in use".to_owned()).and_then(Encoder::finish);
        let failed = seen.err().or(more.as_ref().err().cloned()).or(done.err());
        if let Some(e) = failed {
            crate::util::log(&format!("recorder: {v:?}: {e}"));
            // An encoder that gives up at once: the next one, from the beginning.
            if long < 3 * SECOND && (v.hardware || v.hevc) && shared.ended.lock().unwrap().is_none() {
                trouble = e;
                *shared.clock.lock().unwrap() = Clock::default();
                shared.quit.store(false, Ordering::SeqCst);
                let _ = std::fs::remove_file(path);
                continue;
            }
            shared.end(false, e.clone());
            return Err(e);
        }
        return more;
    }
    Err(format!("No video encoder works on this PC: {trouble}"))
}

/// The clock starts.
fn begin(shared: &Shared, sources: &Sources) {
    let zero = now();
    shared.loud.store(zero, Ordering::Relaxed);
    sources.begin(zero);
    shared.clock.lock().unwrap().zero = Some(zero);
    shared.set(State::Recording);
}

/// What can end a recording by itself, looked at now and then.
fn watch(shared: &Shared, st: &Settings, files: &Files) {
    let bytes: u64 = files.all().iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    shared.bytes.store(bytes, Ordering::Relaxed);
    if let Some(dir) = files.all().first().and_then(|f| f.parent())
        && free_space(dir).is_some_and(|f| f < 150 << 20)
    {
        shared.end(false, "The disk is nearly full: the recording was stopped and saved");
    }
    let clock = shared.clock.lock().unwrap().clone();
    if clock.paused() {
        return;
    }
    let up = match st.stop_after {
        StopAfter::Never => None,
        StopAfter::Minutes => (clock.length(now()) >= st.stop_minutes as i64 * 60 * SECOND).then(|| "The time you set was up"),
        StopAfter::Megabytes => (bytes >= (st.stop_megabytes as u64) << 20).then_some("The size you set was reached"),
        StopAfter::Silence => (now() - shared.loud.load(Ordering::Relaxed) > st.stop_silence as i64 * SECOND).then_some("It was silent for the time you set"),
    };
    if let Some(why) = up {
        shared.end(true, why);
    }
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let w = crate::win::wide(dir.as_os_str());
    let mut free = 0u64;
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[allow(clippy::too_many_arguments)]
fn pictures(
    eye: &mut Eye,
    base: &mut Canvas,
    (size, hd): ((i32, i32), bool),
    st: &Settings,
    marks: &[Badge],
    camera: Option<&Camera>,
    e: &Encoder,
    shared: &Shared,
    files: &Files,
    target: &Target,
) -> Result<(), String> {
    let fps = st.fps as i64;
    let tick = |k: i64| k * SECOND / fps;
    let over = st.webcam_over && !matches!(target, Target::Webcam);
    let mut work = Canvas::default();
    let mut small = Canvas::new(size.0 as usize, size.1 as usize);
    let mut mouse = Mouse::default();
    let mut face: Option<(u64, Canvas)> = None;
    let mut cam_seen = 0;
    let mut last: Option<(Picture, (Option<(i32, i32, isize)>, u64))> = None;
    let mut k = 0i64;
    let mut looked = Instant::now() - Duration::from_secs(1);
    let mut screens = screen::monitors();
    let mut lost = 0u64;
    loop {
        if looked.elapsed() > Duration::from_millis(500) {
            looked = Instant::now();
            watch(shared, st, files);
            screens = screen::monitors();
            if let Eye::Window(w) = eye
                && w.closed()
            {
                shared.end(false, "The window was closed: the recording was stopped and saved");
            }
        }
        // Up to the moment Stop was pressed, not to when it is noticed here.
        let (m, end) = {
            let c = shared.clock.lock().unwrap();
            (c.media(now()), c.end.map(|_| c.length(0)))
        };
        if let Some(end) = end {
            if let Some((p, _)) = &last {
                while tick(k) < end {
                    e.write_picture(p, tick(k), tick(k + 1) - tick(k))?;
                    k += 1;
                }
            }
            if lost > 0 {
                crate::util::log(&format!("recorder: {lost} pictures left out (this PC was too busy)"));
            }
            return Ok(());
        }
        let Some(m) = m else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        if m < tick(k) {
            std::thread::sleep(Duration::from_nanos(((tick(k) - m).min(SECOND / 50) * 100) as u64));
            continue;
        }

        // What is there now.
        let mut changed = last.is_none();
        let mut origin = None;
        match eye {
            Eye::Desktop(d) => {
                let area = {
                    let mut a = shared.area.lock().unwrap();
                    if let Target::Mouse(..) = target {
                        *a = follow_pointer(*a, &screens, screen::pointer());
                    }
                    *a
                };
                changed |= d.grab(area, base);
                origin = Some((area, 1.0));
            }
            Eye::Window(w) => {
                changed |= w.grab(base);
                if let Some(r) = capture::window_rect(match target {
                    Target::Window(h) => *h,
                    _ => 0,
                }) {
                    *shared.area.lock().unwrap() = r;
                    // Another size than at the start is fitted in: the pointer with it.
                    let (fw, _) = compose::inside(r.w as usize, r.h as usize, base.w, base.h);
                    origin = Some((r, fw as f32 / r.w as f32)).filter(|_| on_window(target));
                }
            }
            Eye::Webcam => {
                if let Some((n, p)) = camera.and_then(Camera::picture)
                    && n != cam_seen
                {
                    cam_seen = n;
                    changed = true;
                    if st.webcam_mirror {
                        let mut turned = p.as_ref().clone();
                        mirror(&mut turned);
                        compose::letterbox(&turned, base);
                    } else {
                        compose::letterbox(&p, base);
                    }
                }
                if let Some(e) = camera.and_then(Camera::problem) {
                    shared.end(false, e);
                }
            }
        }
        // The webcam over it.
        if over && let Some((n, p)) = camera.and_then(Camera::picture) {
            if face.as_ref().is_none_or(|f| f.0 != n) {
                face = Some((n, webcam::dress(&p, base.w * st.webcam_share as usize / 100, st.webcam_mirror, st.webcam_round)));
                changed = true;
            }
        }
        // The pointer and its clicks, in the picture's own places.
        let place = |x: i32, y: i32| {
            let (r, k) = origin?;
            let (dx, dy) = ((base.w as f32 - r.w as f32 * k) / 2.0, (base.h as f32 - r.h as f32 * k) / 2.0);
            let near = Region { x: r.x - 64, y: r.y - 64, w: r.w + 128, h: r.h + 128 };
            near.contains(x, y).then(|| (((x - r.x) as f32 * k + dx) as i32, ((y - r.y) as f32 * k + dy) as i32))
        };
        let hand = Pointer::place();
        let shown = hand.filter(|_| st.draw_mouse).and_then(|(x, y, c)| place(x, y).map(|(x, y)| (x, y, c)));
        if st.clicks {
            let at = screen::pointer();
            for right in [false, true] {
                let held = mouse.clicks.iter_mut().find(|c| c.held && c.right == right);
                match (down(right), held) {
                    (true, None) => mouse.clicks.push(Click { at, since: Instant::now(), right, held: true }),
                    (true, Some(c)) => c.at = at,
                    (false, Some(c)) => (c.held, c.since) = (false, Instant::now()),
                    _ => {}
                }
            }
            changed |= !mouse.clicks.is_empty();
            mouse.clicks.retain(|c| c.held || c.since.elapsed() < RING);
        }

        let kk = (m * fps / SECOND).max(k);
        // The encoder is far behind: leave pictures out rather than fill the memory.
        if e.waiting() > 2 * fps as u64 {
            lost += (kk - k + 1) as u64;
            k = kk + 1;
            continue;
        }
        let like = (shown, face.as_ref().map_or(0, |f| f.0));
        let picture = match &last {
            Some((p, l)) if !changed && *l == like => p.clone(),
            _ => {
                let on_top = shown.is_some() || !mouse.clicks.is_empty() || face.is_some() || !marks.is_empty();
                let mut from = &*base;
                if on_top {
                    work.copy_from(base);
                    let light = (work.h as f32 / 36.0).clamp(18.0, 44.0);
                    if st.highlight && let Some((x, y, _)) = shown {
                        work.circle(x as f32, y as f32, light, None, LIGHT, 0.35);
                    }
                    for c in &mouse.clicks {
                        let Some((x, y)) = place(c.at.0, c.at.1) else { continue };
                        let color = if c.right { RIGHT } else { LEFT };
                        let t = if c.held { 0.0 } else { c.since.elapsed().as_secs_f32() / RING.as_secs_f32() };
                        let grow = 1.0 - (1.0 - t.min(1.0)).powi(3);
                        work.circle(x as f32, y as f32, light * 0.6, None, color, 0.35 * (1.0 - grow));
                        work.circle(x as f32, y as f32, light * (0.6 + 0.6 * grow), Some(3.0), color, 1.0 - t.min(1.0));
                    }
                    if let Some((x, y, c)) = shown {
                        mouse.pointer.draw(&mut work, x, y, c);
                    }
                    if let Some((_, f)) = &face {
                        let (x, y) = corner(st.webcam_corner, (work.w, work.h), (f.w, f.h));
                        work.image(f, x, y, 1.0);
                    }
                    for b in marks {
                        let (x, y) = corner(b.corner, (work.w, work.h), (b.image.w, b.image.h));
                        work.image(&b.image, x, y, b.alpha);
                    }
                    from = &work;
                }
                if (from.w, from.h) != (small.w, small.h) {
                    compose::scale(from, &mut small);
                    from = &small;
                }
                e.picture(|out| compose::to_nv12(from, out, hd))?
            }
        };
        // Moments missed: the picture before stays until this one, so the recording has every
        // frame it should.
        if let Some((p, _)) = &last {
            k = k.max(kk - fps);
            while k < kk {
                e.write_picture(p, tick(k), tick(k + 1) - tick(k))?;
                k += 1;
            }
        }
        k = kk;
        e.write_picture(&picture, tick(k), tick(k + 1) - tick(k))?;
        k += 1;
        last = Some((picture, like));
    }
}

fn mirror(c: &mut Canvas) {
    let w = c.w;
    for row in c.px.chunks_exact_mut(w * 4) {
        for x in 0..w / 2 {
            for i in 0..4 {
                row.swap(x * 4 + i, (w - 1 - x) * 4 + i);
            }
        }
    }
}

/// The pointer is on the window recorded, not on one in front of it.
fn on_window(target: &Target) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, WindowFromPoint};
    let Target::Window(h) = target else { return true };
    let (x, y) = screen::pointer();
    unsafe {
        let root = |w| GetAncestor(w, GA_ROOTOWNER) as isize;
        root(WindowFromPoint(POINT { x, y })) == root(*h as *mut _)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_are_left_out_of_the_clock() {
        let mut c = Clock { zero: Some(100), ..Default::default() };
        assert_eq!((c.media(99), c.media(100), c.media(150)), (None, Some(0), Some(50)));
        c.pause(200);
        c.pause(210); // pressed twice
        assert_eq!((c.media(199), c.media(200), c.media(5000), c.length(5000)), (Some(99), None, None, 100));
        c.resume(300);
        assert_eq!((c.media(250), c.media(300), c.media(310), c.length(310)), (None, Some(100), Some(110), 110));
        c.pause(400);
        // Stopped in a pause: it ends where that began.
        c.stop(900);
        assert_eq!((c.end, c.length(9999)), (Some(400), 200));
    }

    #[test]
    fn the_area_glides_after_the_pointer_and_stays_on_the_screen() {
        let screens = [screen::Monitor { handle: 0, index: 0, left: 0, top: 0, width: 1920, height: 1080, primary: true }];
        let mut r = Region { x: 0, y: 0, w: 640, h: 480 };
        for _ in 0..40 {
            r = follow_pointer(r, &screens, (1000, 500));
        }
        assert_eq!((r.x, r.y), (680, 260));
        for _ in 0..60 {
            r = follow_pointer(r, &screens, (1919, 1079));
        }
        assert_eq!((r.x, r.y), (1280, 600));
    }

    #[test]
    fn badges_go_to_their_corner() {
        assert_eq!(corner(0, (1000, 500), (100, 50)), (890, 440));
        assert_eq!(corner(1, (1000, 500), (100, 50)), (10, 440));
        assert_eq!(corner(2, (1000, 500), (100, 50)), (890, 10));
        assert_eq!(corner(3, (1000, 500), (100, 50)), (10, 10));
    }
}
