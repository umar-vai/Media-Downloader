//! The screens, areas on them, and what the screen recorder remembers.

use std::path::PathBuf;

use super::hotkeys::Hotkey;

pub const FRAME_RATES: [u32; 6] = [15, 24, 25, 30, 50, 60];
/// The resolutions to choose from, by the picture's shorter side.
pub const HEIGHTS: [(&str, u32); 8] = [("4K (2160p)", 2160), ("2K (1440p)", 1440), ("1080p", 1080), ("720p", 720), ("480p", 480), ("360p", 360), ("240p", 240), ("180p", 180)];
pub const QUALITIES: [(&str, u32); 5] = [("Best (100)", 100), ("High (80)", 80), ("Medium (60)", 60), ("Small (40)", 40), ("Smallest (20)", 20)];
pub const SOUND_RATES: [u32; 4] = [96, 128, 160, 192];
pub const CORNERS: [&str; 4] = ["Bottom right", "Bottom left", "Top right", "Top left"];
/// The sizes an area can be given (the toolbar's and the window's menus).
pub const SIZES: [(i32, i32); 9] = [(640, 480), (854, 480), (1024, 768), (1280, 720), (1366, 768), (1600, 900), (1920, 1080), (720, 1280), (1080, 1920)];
/// The least a side of an area can be: some graphics cards take nothing smaller.
pub const LEAST: i32 = 64;

/// A screen, in physical pixels on the virtual desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub handle: isize,
    pub index: usize,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

impl Monitor {
    pub fn rect(&self) -> Region {
        Region { x: self.left, y: self.top, w: self.width, h: self.height }
    }
    pub fn label(&self) -> String {
        format!("Screen {}{}: {}×{}", self.index + 1, if self.primary { " (main)" } else { "" }, self.width, self.height)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Region {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    /// Kept inside `b`, moved rather than cut where it fits.
    pub fn moved_into(self, b: Region) -> Region {
        Region { x: self.x.min(b.x + b.w - self.w).max(b.x), y: self.y.min(b.y + b.h - self.h).max(b.y), ..self }
    }
}

pub fn even(v: i32) -> i32 {
    let v = v.max(2);
    v - v % 2
}

/// An area cut to what is in `bounds`, at least [`LEAST`] and of even size (as video needs).
pub fn normalize(r: Region, bounds: Region) -> Region {
    let (x1, x2) = (r.x.min(r.x + r.w).max(bounds.x), r.x.max(r.x + r.w).min(bounds.x + bounds.w));
    let (y1, y2) = (r.y.min(r.y + r.h).max(bounds.y), r.y.max(r.y + r.h).min(bounds.y + bounds.h));
    let (w, h) = (even((x2 - x1).max(LEAST).min(bounds.w)), even((y2 - y1).max(LEAST).min(bounds.h)));
    Region { x: x1, y: y1, w, h }.moved_into(bounds)
}

/// The recording's size for an area: as it is, or no higher than `height` (0: as it is), and no
/// larger than H.264 goes.
pub fn output_size(w: i32, h: i32, height: u32) -> (i32, i32) {
    let mut k = 1.0f64;
    // A portrait area is measured by its width: 1080p is 1080 across there.
    let short = w.min(h);
    if height > 0 && short > height as i32 {
        k = height as f64 / short as f64;
    }
    k = k.min(4096.0 / w as f64).min(4096.0 / h as f64);
    if k >= 1.0 {
        return (even(w), even(h));
    }
    // The nearest even size: 480p of a wide screen is 854 across, not 852.
    let near = |v: i32| ((v as f64 * k / 2.0).round() as i32 * 2).max(2);
    (near(w), near(h))
}

/// The resolutions a recording of this size can have, as the menu shows them (the name, a tab and
/// the video's real size) with what [`output_size`] takes. Only smaller ones: a picture made larger
/// gets no sharper. While the size isn't known: all of them, by name.
pub fn resolutions(from: Option<(i32, i32)>) -> Vec<(String, u32)> {
    let Some((w, h)) = from else {
        return std::iter::once(("Full size".to_owned(), 0)).chain(HEIGHTS.iter().map(|(n, p)| (n.to_string(), *p))).collect();
    };
    let short = w.min(h) as u32;
    let line = |name: &str, p: u32| {
        let (w, h) = output_size(w, h, p);
        (format!("{name}\t{w} × {h}"), p)
    };
    let full = HEIGHTS.iter().find(|q| q.1 == short).map_or("Full size".to_owned(), |q| format!("Full size, {}", q.0));
    std::iter::once(line(&full, 0)).chain(HEIGHTS.iter().filter(|q| q.1 < short).map(|q| line(q.0, q.1))).collect()
}

/// The screens, in physical pixels (the app is per-monitor DPI aware).
pub fn monitors() -> Vec<Monitor> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let list = unsafe { &mut *(data as *mut Vec<Monitor>) };
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut info) } != 0 {
            let r = info.rcMonitor;
            list.push(Monitor {
                handle: m as isize,
                index: list.len(),
                left: r.left,
                top: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
                primary: info.dwFlags & 1 != 0,
            });
        }
        1
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut list as *mut _ as LPARAM);
    }
    list
}

/// All the screens together.
pub fn desktop() -> Region {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        Region {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// The screen a point is on (the nearest one, for a point on none).
pub fn screen_at(list: &[Monitor], x: i32, y: i32) -> Option<Monitor> {
    let off = |m: &Monitor| {
        let dx = (m.left - x).max(x - (m.left + m.width - 1)).max(0) as i64;
        let dy = (m.top - y).max(y - (m.top + m.height - 1)).max(0) as i64;
        dx * dx + dy * dy
    };
    list.iter().min_by_key(|m| off(m)).copied()
}

pub fn pointer() -> (i32, i32) {
    let mut p = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
    (p.x, p.y)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Area,
    Screen,
    Window,
    Mouse,
    Webcam,
    Sound,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Area, Mode::Screen, Mode::Window, Mode::Mouse, Mode::Webcam, Mode::Sound];
}

/// When a recording ends by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StopAfter {
    #[default]
    Never,
    Minutes,
    Megabytes,
    Silence,
}

/// What happens once it has ended by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Then {
    #[default]
    Nothing,
    Again,
    Exit,
    ShutDown,
}

/// What to record, and how. (Older versions' files are read too: what they named the same is the
/// same.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub region: Option<Region>,
    pub monitor: usize,
    /// Every screen, as one picture.
    pub all_screens: bool,
    /// The area that follows the pointer.
    pub mouse_size: (i32, i32),
    /// Areas used before, the last one first.
    pub recent: Vec<Region>,
    pub output_dir: PathBuf,

    pub fps: u32,
    /// The most rows a recording has; 0: as many as the area.
    pub height: u32,
    /// 10 to 100.
    pub level: u32,
    pub hevc: bool,
    pub no_gpu: bool,

    pub system_audio: bool,
    pub speaker: Option<String>,
    pub microphone: Option<String>,
    /// The last one used, for switching it back on.
    pub last_microphone: Option<String>,
    pub system_volume: f32,
    pub mic_volume: f32,
    pub sound_rate: u32,
    /// Each source in a WAV of its own beside the video.
    pub save_tracks: bool,
    /// Sound only: MP3, else M4A; and WAV.
    pub sound_mp3: bool,
    pub sound_wav: bool,

    pub draw_mouse: bool,
    pub clicks: bool,
    pub highlight: bool,

    pub webcam: Option<String>,
    pub webcam_over: bool,
    pub webcam_corner: usize,
    /// Its width, percent of the picture's.
    pub webcam_share: u32,
    pub webcam_mirror: bool,
    pub webcam_round: bool,

    pub logo: Option<PathBuf>,
    pub logo_corner: usize,
    pub logo_opacity: u32,
    pub label: String,
    pub label_corner: usize,

    pub countdown: u32,
    pub hide_window: bool,
    pub on_top: bool,

    pub stop_after: StopAfter,
    pub stop_minutes: u32,
    pub stop_megabytes: u32,
    pub stop_silence: u32,
    pub then: Then,

    pub planned: bool,
    /// Minutes after midnight.
    pub planned_at: u32,
    pub planned_minutes: u32,
    pub planned_daily: bool,

    pub key_record: Hotkey,
    pub key_pause: Hotkey,
    pub key_shot: Hotkey,
    pub key_draw: Hotkey,

    /// "png", "jpg" or "bmp".
    pub shot_format: String,
    pub shot_quality: u8,
    pub shot_mouse: bool,
    pub shot_copy: bool,
    /// A screenshot every so many seconds while this is on (0: one).
    pub shot_every: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Area,
            region: None,
            monitor: 0,
            all_screens: false,
            mouse_size: (1280, 720),
            recent: Vec::new(),
            output_dir: crate::paths::home_dir().unwrap_or_default().join("Videos").join("Media Downloader"),
            fps: 30,
            height: 0,
            level: 80,
            hevc: false,
            no_gpu: false,
            system_audio: true,
            speaker: None,
            microphone: None,
            last_microphone: None,
            system_volume: 1.0,
            mic_volume: 1.0,
            sound_rate: 192,
            save_tracks: false,
            sound_mp3: true,
            sound_wav: false,
            draw_mouse: true,
            clicks: false,
            highlight: false,
            webcam: None,
            webcam_over: false,
            webcam_corner: 0,
            webcam_share: 20,
            webcam_mirror: true,
            webcam_round: false,
            logo: None,
            logo_corner: 2,
            logo_opacity: 80,
            label: String::new(),
            label_corner: 1,
            countdown: 0,
            hide_window: true,
            on_top: false,
            stop_after: StopAfter::Never,
            stop_minutes: 30,
            stop_megabytes: 2000,
            stop_silence: 30,
            then: Then::Nothing,
            planned: false,
            planned_at: 20 * 60,
            planned_minutes: 60,
            planned_daily: false,
            key_record: Hotkey { mods: 0, key: 0x7B },
            key_pause: Hotkey { mods: 4, key: 0x7B },
            key_shot: Hotkey { mods: 0, key: 0x7A },
            key_draw: Hotkey { mods: 6, key: 0x44 },
            shot_format: "png".into(),
            shot_quality: 90,
            shot_mouse: false,
            shot_copy: false,
            shot_every: 0,
        }
    }
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("screen-recorder.json")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.mend();
        s
    }

    /// Values a file edited by hand, or an older version, can hold.
    pub fn mend(&mut self) {
        // Explorer takes only backslashes.
        self.output_dir = self.output_dir.components().collect();
        self.fps = self.fps.clamp(5, 120);
        self.level = self.level.clamp(10, 100);
        self.sound_rate = *SOUND_RATES.iter().min_by_key(|r| r.abs_diff(self.sound_rate)).unwrap();
        self.webcam_share = self.webcam_share.clamp(5, 60);
        self.mouse_size = (even(self.mouse_size.0.clamp(LEAST, 4096)), even(self.mouse_size.1.clamp(LEAST, 4096)));
        self.countdown = self.countdown.min(10);
        for v in [&mut self.system_volume, &mut self.mic_volume] {
            *v = if v.is_finite() { v.clamp(0.0, 2.0) } else { 1.0 };
        }
        self.recent.truncate(6);
        self.stop_minutes = self.stop_minutes.max(1);
        self.stop_megabytes = self.stop_megabytes.max(10);
        self.stop_silence = self.stop_silence.max(3);
        self.planned_at %= 24 * 60;
        self.planned_minutes = self.planned_minutes.max(1);
        if !self.sound_mp3 && !self.sound_wav {
            self.sound_mp3 = true;
        }
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(file(), text);
        }
    }

    /// An area used now: first among those used before.
    pub fn used(&mut self, r: Region) {
        self.recent.retain(|o| (o.w, o.h, o.x, o.y) != (r.w, r.h, r.x, r.y));
        self.recent.insert(0, r);
        self.recent.truncate(6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Region = Region { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn areas_are_cut_to_the_screen_and_even() {
        let n = |x, y, w, h| normalize(Region { x, y, w, h }, HD);
        assert_eq!(n(100, 100, 641, 481), Region { x: 100, y: 100, w: 640, h: 480 });
        // Dragged up and to the left.
        assert_eq!(n(200, 200, -100, -100), Region { x: 100, y: 100, w: 100, h: 100 });
        // Past the edges: cut there, not moved.
        assert_eq!(n(-50, -50, 300, 300), Region { x: 0, y: 0, w: 250, h: 250 });
        assert_eq!(n(1800, 1000, 500, 500), Region { x: 1800, y: 1000, w: 120, h: 80 });
        // Tiny, and at the corner: the least there is, still on the screen.
        assert_eq!(n(1919, 1079, 1, 1), Region { x: 1856, y: 1016, w: 64, h: 64 });
        // On a screen to the left of the main one.
        let left = Region { x: -1280, y: 200, w: 1280, h: 1024 };
        assert_eq!(normalize(Region { x: -100, y: 0, w: 500, h: 500 }, left), Region { x: -100, y: 200, w: 100, h: 300 });
    }

    #[test]
    fn the_recording_is_made_smaller_only() {
        assert_eq!(output_size(1920, 1080, 0), (1920, 1080));
        assert_eq!(output_size(1920, 1080, 720), (1280, 720));
        assert_eq!(output_size(640, 480, 720), (640, 480));
        assert_eq!(output_size(1080, 1920, 720), (720, 1280));
        assert_eq!(output_size(1920, 1080, 480), (854, 480));
        // Three screens beside each other are more than H.264 takes.
        assert_eq!(output_size(5760, 1080, 0), (4096, 768));
    }

    #[test]
    fn the_resolutions_tell_the_real_size_and_none_is_larger() {
        let list = |w, h| resolutions(Some((w, h))).into_iter().map(|r| r.0.replace('\t', ": ")).collect::<Vec<_>>();
        assert_eq!(list(1920, 1080), ["Full size, 1080p: 1920 × 1080", "720p: 1280 × 720", "480p: 854 × 480", "360p: 640 × 360", "240p: 426 × 240", "180p: 320 × 180"]);
        assert_eq!(list(3840, 2160)[..3], ["Full size, 4K (2160p): 3840 × 2160", "2K (1440p): 2560 × 1440", "1080p: 1920 × 1080"]);
        assert_eq!(list(700, 500)[..2], ["Full size: 700 × 500", "480p: 672 × 480"]);
        // Tall: measured across. And one smaller than them all.
        assert_eq!(list(1080, 1920)[1], "720p: 720 × 1280");
        assert_eq!(list(300, 100), ["Full size: 300 × 100"]);
        assert_eq!(resolutions(None).len(), HEIGHTS.len() + 1);
    }

    #[test]
    fn an_older_versions_file_keeps_what_it_said() {
        let old = r#"{"region":{"x":3,"y":6,"w":1664,"h":1074},"monitor":0,"output_dir":"D:\\video","fps":60,"quality":"High",
            "resolution":"Original","encoder":"auto","container":"MP4","draw_mouse":false,"system_audio":true,"speaker":null,
            "microphone":"Headset (CMF)","system_volume":1.0,"mic_volume":0.5,"webcam":null,"webcam_position":"Bottom right","webcam_size":"Small"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!((s.fps, s.draw_mouse, s.mic_volume, s.region.unwrap().w), (60, false, 0.5, 1664));
        assert_eq!((s.microphone.as_deref(), s.output_dir), (Some("Headset (CMF)"), PathBuf::from("D:\\video")));
    }

    #[test]
    fn a_point_beside_the_screens_belongs_to_the_nearest() {
        let m = |index, left, top, width, height| Monitor { handle: 0, index, left, top, width, height, primary: index == 0 };
        let two = [m(0, 0, 0, 1920, 1080), m(1, 1920, 200, 1280, 720)];
        assert_eq!(screen_at(&two, 1919, 1079).unwrap().index, 0);
        assert_eq!(screen_at(&two, 1920, 300).unwrap().index, 1);
        assert_eq!(screen_at(&two, 3000, 50).unwrap().index, 1);
        assert!(screen_at(&[], 0, 0).is_none());
    }
}
