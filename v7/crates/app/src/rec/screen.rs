//! The screen recorder's engine (Media Downloader's own, from version 6's
//! `screen_recorder_engine.py`).
//!
//! * The screen (and the webcam, if chosen) is captured by one ffmpeg process into a Matroska
//!   "part": Matroska survives a crash or a power cut, MP4 doesn't.
//! * The system sound (WASAPI loopback) and the microphone are recorded here ([`super::audio`]),
//!   because ffmpeg on Windows can't record loopback. Each track remembers when its first sample
//!   came and the video's start is read from ffmpeg's log, so they are lined up exactly.
//! * Pause ends the part; Resume starts a new one. Stop ends the last, gives each part its audio
//!   (mixed into one track) and joins the parts without encoding the video again.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::audio::{self, Track};

pub const FRAME_RATES: [u32; 4] = [15, 24, 30, 60];
pub const QUALITIES: [(&str, u32); 3] = [("High", 18), ("Balanced", 23), ("Small", 28)];
pub const RESOLUTIONS: [(&str, u32); 4] = [("Original", 0), ("1080p", 1080), ("720p", 720), ("480p", 480)];
pub const ENCODERS: [(&str, &str); 5] = [
    ("Auto", "auto"),
    ("CPU (x264)", "x264"),
    ("NVIDIA (NVENC)", "nvenc"),
    ("Intel (Quick Sync)", "qsv"),
    ("AMD (AMF)", "amf"),
];
pub const WEBCAM_POSITIONS: [&str; 4] = ["Bottom right", "Bottom left", "Top right", "Top left"];
pub const WEBCAM_SIZES: [(&str, f32); 3] = [("Small", 0.18), ("Medium", 0.25), ("Large", 0.33)];
const MIN_REGION: i32 = 64;

/// A screen, in physical pixels on the virtual desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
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
        format!(
            "Screen {}{}: {}×{}",
            self.index + 1,
            if self.primary { " (main)" } else { "" },
            self.width,
            self.height
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// What to record, and how.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None`: a whole screen (`monitor`).
    pub region: Option<Region>,
    pub monitor: usize,
    pub output_dir: PathBuf,
    pub fps: u32,
    pub quality: String,
    pub resolution: String,
    pub encoder: String,
    /// "MP4" or "MKV".
    pub container: String,
    pub draw_mouse: bool,
    pub system_audio: bool,
    pub speaker: Option<String>,
    pub microphone: Option<String>,
    pub system_volume: f32,
    pub mic_volume: f32,
    pub webcam: Option<String>,
    pub webcam_position: String,
    pub webcam_size: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            region: None,
            monitor: 0,
            output_dir: dirs::home_dir()
                .unwrap_or_default()
                .join("Videos")
                .join("Media Downloader"),
            fps: 30,
            quality: "High".into(),
            resolution: "Original".into(),
            encoder: "auto".into(),
            container: "MP4".into(),
            draw_mouse: true,
            system_audio: true,
            speaker: None,
            microphone: None,
            system_volume: 1.0,
            mic_volume: 1.0,
            webcam: None,
            webcam_position: "Bottom right".into(),
            webcam_size: "Small".into(),
        }
    }
}

pub fn even(v: i32) -> i32 {
    let v = v.max(2);
    v - v % 2
}

/// A capture rectangle kept inside `bounds`, at least [`MIN_REGION`] and of even size (H.264).
pub fn normalize(r: Region, bounds: Option<Region>) -> Region {
    let (mut x, mut y, mut w, mut h) = (r.x, r.y, r.w, r.h);
    if w < 0 {
        x += w;
        w = -w;
    }
    if h < 0 {
        y += h;
        h = -h;
    }
    if let Some(b) = bounds {
        x = x.min(b.x + b.w - MIN_REGION).max(b.x);
        y = y.min(b.y + b.h - MIN_REGION).max(b.y);
        w = w.min(b.x + b.w - x);
        h = h.min(b.y + b.h - y);
    }
    Region { x, y, w: even(w.max(MIN_REGION)), h: even(h.max(MIN_REGION)) }
}

pub fn output_size(r: Region, resolution: &str) -> (i32, i32) {
    let target = RESOLUTIONS
        .iter()
        .find(|(n, _)| *n == resolution)
        .map_or(0, |(_, t)| *t as i32);
    if target == 0 || r.h <= target {
        return (even(r.w), even(r.h));
    }
    let scale = target as f64 / r.h as f64;
    (even((r.w as f64 * scale).round() as i32), even(target))
}

/// The screens, in physical pixels (the app is per-monitor DPI aware).
pub fn monitors() -> Vec<Monitor> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let list = unsafe { &mut *(data as *mut Vec<Monitor>) };
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut info) } != 0 {
            let r = info.rcMonitor;
            list.push(Monitor {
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
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            &mut list as *mut _ as LPARAM,
        );
    }
    list
}

fn quiet(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}

fn output_of(ffmpeg: &Path, args: &[&str]) -> (bool, String) {
    match quiet(Command::new(ffmpeg).args(args)).output() {
        Ok(o) => (
            o.status.success(),
            format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        ),
        Err(_) => (false, String::new()),
    }
}

/// The H.264 encoders that really work on this PC (x264 always). Slow: call off the UI thread.
pub fn usable_encoders(ffmpeg: &Path) -> Vec<String> {
    let mut usable = vec!["x264".to_owned()];
    let (_, listing) = output_of(ffmpeg, &["-hide_banner", "-encoders"]);
    for (key, codec) in [("nvenc", "h264_nvenc"), ("qsv", "h264_qsv"), ("amf", "h264_amf")] {
        if !listing.contains(codec) {
            continue;
        }
        let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i"]
            .map(String::from)
            .to_vec();
        args.push("color=c=black:s=320x240:r=30:d=0.2".into());
        args.extend(video_codec_args(key, "Balanced", 30, false));
        args.extend(["-f".into(), "null".into(), "-".into()]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        if output_of(ffmpeg, &refs).0 {
            usable.push(key.to_owned());
        }
    }
    usable
}

/// Whether Desktop Duplication capture (GPU, low CPU, full-screen games) works here.
pub fn ddagrab_works(ffmpeg: &Path) -> bool {
    let (_, filters) = output_of(ffmpeg, &["-hide_banner", "-filters"]);
    filters.contains("ddagrab")
        && output_of(
            ffmpeg,
            &[
                "-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i",
                "ddagrab=framerate=5", "-vf", "hwdownload,format=bgra", "-frames:v", "2", "-f",
                "null", "-",
            ],
        )
        .0
}

/// The webcams (DirectShow video devices) ffmpeg sees.
pub fn webcams(ffmpeg: &Path) -> Vec<String> {
    let (_, text) = output_of(
        ffmpeg,
        &["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"],
    );
    parse_dshow_video(&text)
}

pub fn parse_dshow_video(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut old_format_video = false;
    for line in text.lines() {
        if line.contains("DirectShow video devices") {
            old_format_video = true;
            continue;
        }
        if line.contains("DirectShow audio devices") {
            old_format_video = false;
            continue;
        }
        if line.contains("Alternative name") {
            continue;
        }
        let Some(start) = line.find('"') else { continue };
        let Some(len) = line[start + 1..].find('"') else { continue };
        let name = &line[start + 1..start + 1 + len];
        let tail = &line[start + 2 + len..];
        if tail.contains("(video)") || (old_format_video && !tail.contains("(audio)")) {
            out.push(name.to_owned());
        }
    }
    out
}

pub fn video_codec_args(encoder: &str, quality: &str, fps: u32, heavy: bool) -> Vec<String> {
    let crf = QUALITIES.iter().find(|(n, _)| *n == quality).map_or(18, |(_, c)| *c);
    let gop = (fps.max(1) * 2).to_string(); // a keyframe every 2 s: quick seeking in the editor
    let v: Vec<String> = match encoder {
        "nvenc" => vec![
            "-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &(crf + 1).to_string(),
            "-b:v", "0", "-g", &gop, "-pix_fmt", "yuv420p",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        "qsv" => vec![
            "-c:v", "h264_qsv", "-preset", "faster", "-global_quality", &(crf + 2).to_string(),
            "-g", &gop, "-pix_fmt", "nv12",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        "amf" => vec![
            "-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", &crf.to_string(),
            "-qp_p", &(crf + 2).to_string(), "-g", &gop, "-pix_fmt", "yuv420p",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        _ => vec![
            "-c:v", "libx264", "-preset", if heavy { "ultrafast" } else { "veryfast" }, "-crf",
            &crf.to_string(), "-g", &gop, "-pix_fmt", "yuv420p",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    };
    v
}

pub fn resolve_encoder(requested: &str, usable: &[String]) -> String {
    if usable.iter().any(|u| u == requested) {
        return requested.to_owned();
    }
    if requested == "auto" {
        for c in ["nvenc", "qsv", "amf"] {
            if usable.iter().any(|u| u == c) {
                return c.to_owned();
            }
        }
    }
    "x264".to_owned()
}

/// How the screen is grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Gdigrab,
    /// Desktop Duplication on the screen with this index, whose top-left is at this point.
    Ddagrab { output: usize, origin: (i32, i32) },
}

/// One ffmpeg process: the screen (and webcam) into a Matroska part, no sound.
pub fn capture_command(
    s: &Settings,
    region: Region,
    output: &Path,
    engine: Engine,
    encoder: &str,
) -> Vec<String> {
    let Region { x, y, w, h } = region;
    let (out_w, out_h) = output_size(region, &s.resolution);
    let fps = s.fps.max(1);
    let heavy = fps >= 60 || w * h > 1920 * 1080;
    let mouse = if s.draw_mouse { "1" } else { "0" };
    // No -nostdin: Stop sends "q" so ffmpeg closes the file properly. At "info" ffmpeg prints
    // the first frame's time ("start: ..."), for lining up the sound.
    let mut c: Vec<String> = ["-hide_banner", "-loglevel", "info", "-y"].map(String::from).to_vec();
    let mut chain: Vec<String> = Vec::new();
    match engine {
        Engine::Ddagrab { output, origin } => {
            c.extend(["-f".into(), "lavfi".into(), "-i".into()]);
            c.push(format!(
                "ddagrab=output_idx={output}:framerate={fps}:draw_mouse={mouse}:offset_x={}:offset_y={}:video_size={w}x{h}",
                x - origin.0,
                y - origin.1
            ));
            chain.push("hwdownload,format=bgra".into());
        }
        Engine::Gdigrab => {
            for a in [
                "-f", "gdigrab", "-thread_queue_size", "1024", "-framerate", &fps.to_string(),
                "-draw_mouse", mouse, "-offset_x", &x.to_string(), "-offset_y", &y.to_string(),
                "-video_size", &format!("{w}x{h}"), "-i", "desktop",
            ] {
                c.push(a.to_owned());
            }
        }
    }
    if let Some(cam) = &s.webcam {
        for a in ["-f", "dshow", "-thread_queue_size", "512", "-rtbufsize", "128M", "-i"] {
            c.push(a.into());
        }
        c.push(format!("video={cam}"));
    }
    if (out_w, out_h) != (w, h) {
        chain.push(format!("scale={out_w}:{out_h}:flags=bicubic"));
    }
    let pix = if encoder == "qsv" { "nv12" } else { "yuv420p" };
    let mut graph = Vec::new();
    if s.webcam.is_some() {
        let fraction = WEBCAM_SIZES
            .iter()
            .find(|(n, _)| *n == s.webcam_size)
            .map_or(0.18, |(_, f)| *f);
        let cam_w = even((out_w as f32 * fraction).round() as i32);
        let margin = even(((out_w.min(out_h) as f32) * 0.02).round() as i32).max(8);
        let px = if s.webcam_position.contains("left") { margin.to_string() } else { format!("W-w-{margin}") };
        let py = if s.webcam_position.contains("Top") { margin.to_string() } else { format!("H-h-{margin}") };
        let screen = if chain.is_empty() { "null".to_owned() } else { chain.join(",") };
        graph.push(format!("[0:v]{screen}[screen]"));
        graph.push(format!("[1:v]scale={cam_w}:-2[cam]"));
        graph.push(format!(
            "[screen][cam]overlay={px}:{py}:eof_action=pass:shortest=0,format={pix}[vout]"
        ));
    } else {
        chain.push(format!("format={pix}"));
        graph.push(format!("[0:v]{}[vout]", chain.join(",")));
    }
    c.extend(["-filter_complex".into(), graph.join(";"), "-map".into(), "[vout]".into(), "-an".into()]);
    c.extend(video_codec_args(encoder, &s.quality, fps, heavy));
    c.extend(
        ["-r", &fps.to_string(), "-progress", "pipe:1", "-nostats", "-f", "matroska"].map(String::from),
    );
    c.push(output.display().to_string());
    c
}

/// A sound track to add to a part.
#[derive(Clone, Debug, PartialEq)]
pub struct PartTrack {
    pub path: PathBuf,
    /// Seconds after the first video frame (negative: before it).
    pub offset: f64,
    pub volume: f32,
}

/// The part's video, copied, with its sound lined up and mixed; cut at `duration`.
pub fn mux_command(ffmpeg: &Path, video: &Path, tracks: &[PartTrack], output: &Path, duration: Option<f64>) -> Vec<String> {
    let mut c: Vec<String> = vec![ffmpeg.display().to_string()];
    c.extend(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"].map(String::from));
    c.push(video.display().to_string());
    for t in tracks {
        c.push("-i".into());
        c.push(t.path.display().to_string());
    }
    let limit: Vec<String> = match duration {
        Some(d) if d > 0.0 => vec!["-t".into(), format!("{d:.3}")],
        _ => vec![],
    };
    if tracks.is_empty() {
        c.extend(["-map", "0:v:0", "-c", "copy"].map(String::from));
        c.extend(limit);
        c.extend(["-f".into(), "matroska".into(), output.display().to_string()]);
        return c;
    }
    let mut graph = Vec::new();
    let mut labels = String::new();
    for (n, t) in tracks.iter().enumerate() {
        let i = n + 1;
        let mut steps = Vec::new();
        if t.offset > 0.0005 {
            steps.push(format!("adelay={}:all=1", (t.offset * 1000.0).round() as i64));
        } else if t.offset < -0.0005 {
            steps.push(format!("atrim=start={:.3},asetpts=PTS-STARTPTS", -t.offset));
        }
        if (t.volume - 1.0).abs() > 0.001 {
            steps.push(format!("volume={:.3}", t.volume));
        }
        steps.push(format!("aresample={}", audio::RATE));
        graph.push(format!("[{i}:a]{}[a{i}]", steps.join(",")));
        labels.push_str(&format!("[a{i}]"));
    }
    // Never pad without a length: apad is endless, and with a copied video ffmpeg ignores
    // -shortest and never ends (version 6's "recording never finishes" bug).
    let pad = match duration {
        Some(d) if d > 0.0 => format!(",apad=whole_dur={d:.3}"),
        _ => String::new(),
    };
    if tracks.len() > 1 {
        graph.push(format!(
            "{labels}amix=inputs={}:duration=longest:normalize=0{pad}[aout]",
            tracks.len()
        ));
    } else if let Some(last) = graph.last_mut() {
        let cut = last.rfind('[').unwrap_or(last.len());
        *last = format!("{}{pad}[aout]", &last[..cut]);
    }
    c.extend(["-filter_complex".into(), graph.join(";")]);
    c.extend(["-map", "0:v:0", "-map", "[aout]", "-c:v", "copy", "-c:a", "aac", "-b:a", "192k"].map(String::from));
    c.extend(limit);
    c.extend(["-f".into(), "matroska".into(), output.display().to_string()]);
    c
}

pub fn join_command(ffmpeg: &Path, list: &Path, output: &Path) -> Vec<String> {
    let mut c: Vec<String> = vec![ffmpeg.display().to_string()];
    c.extend(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"].map(String::from));
    c.push(list.display().to_string());
    c.extend(["-map", "0", "-c", "copy"].map(String::from));
    if output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
    {
        c.extend(["-movflags".into(), "+faststart".into()]);
    }
    c.push(output.display().to_string());
    c
}

/// The first frame's time from ffmpeg's `Duration: N/A, start: 1794949616.662669, ...`: an
/// Instant, from whichever clock (wall or since boot) the value is close to.
pub fn capture_start(line: &str, wall_now: f64, now: Instant, since_boot: f64) -> Option<Instant> {
    let at = line.find("start:")?;
    let value: f64 = line[at + 6..]
        .trim_start()
        .split(|c: char| c == ',' || c.is_whitespace())
        .next()?
        .parse()
        .ok()?;
    let back = |secs: f64| {
        if secs >= 0.0 {
            now.checked_sub(Duration::from_secs_f64(secs))
        } else {
            Some(now + Duration::from_secs_f64(-secs))
        }
    };
    if (value - wall_now).abs() < 120.0 {
        return back(wall_now - value);
    }
    if (value - since_boot).abs() < 120.0 {
        return back(since_boot - value);
    }
    None
}

fn hms(s: &str) -> Option<f64> {
    let mut it = s.split(':');
    let h: f64 = it.next()?.trim().parse().ok()?;
    let m: f64 = it.next()?.trim().parse().ok()?;
    let sec: f64 = it.next()?.trim().split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// A part's length from ffmpeg's `Duration: 00:01:02.50` (none for N/A), else from the last
/// `time=` it printed while reading the whole stream.
pub fn probe_length(ffmpeg: &Path, path: &Path) -> Option<f64> {
    let p = path.display().to_string();
    let (_, text) = output_of(ffmpeg, &["-hide_banner", "-nostdin", "-i", &p]);
    if let Some(at) = text.find("Duration:")
        && let Some(v) = hms(&text[at + 9..]).filter(|v| *v > 0.0)
    {
        return Some(v);
    }
    let (_, text) = output_of(
        ffmpeg,
        &["-hide_banner", "-nostdin", "-i", &p, "-map", "0:v:0", "-c", "copy", "-f", "null", "-"],
    );
    text.rfind("time=").and_then(|at| hms(&text[at + 5..])).filter(|v| *v > 0.0)
}

fn since_boot() -> f64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() as f64 / 1000.0 }
}

/// One stretch of recording.
struct Part {
    video: PathBuf,
    child: Option<Child>,
    tracks: Vec<Track>,
    /// The first frame, from ffmpeg's log; else when the process started.
    first_frame: Arc<Mutex<Option<Instant>>>,
    started: Instant,
    ended: Option<Instant>,
    log: Arc<Mutex<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Recording,
    Paused,
}

pub struct Session {
    pub settings: Settings,
    region: Region,
    engine: Engine,
    encoder: String,
    ffmpeg: PathBuf,
    work: PathBuf,
    parts: Vec<Part>,
    pub stem: String,
}

impl Session {
    /// Start recording `region` (physical pixels) with `encoder` (from [`resolve_encoder`]).
    pub fn start(settings: Settings, ffmpeg: PathBuf, region: Region, engine: Engine, encoder: String) -> Result<Self, String> {
        std::fs::create_dir_all(&settings.output_dir).map_err(|e| e.to_string())?;
        let stem = chrono::Local::now().format("Recording %Y-%m-%d %H-%M-%S").to_string();
        let work = settings.output_dir.join(format!(".{stem}.parts"));
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let mut s = Session { settings, region, engine, encoder, ffmpeg, work, parts: Vec::new(), stem };
        s.open_part()?;
        Ok(s)
    }

    fn open_part(&mut self) -> Result<(), String> {
        let n = self.parts.len();
        let video = self.work.join(format!("part{n:03}.mkv"));
        let args = capture_command(&self.settings, self.region, &video, self.engine, &self.encoder);
        let mut child = quiet(
            Command::new(&self.ffmpeg)
                .args(&args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        )
        .spawn()
        .map_err(|e| format!("ffmpeg couldn't start: {e}"))?;
        let first_frame = Arc::new(Mutex::new(None));
        let log = Arc::new(Mutex::new(String::new()));
        if let Some(err) = child.stderr.take() {
            let first = first_frame.clone();
            let log = log.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if first.lock().unwrap().is_none() && line.contains("start:") {
                        let wall = SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .map_or(0.0, |d| d.as_secs_f64());
                        if let Some(at) = capture_start(&line, wall, Instant::now(), since_boot()) {
                            *first.lock().unwrap() = Some(at);
                        }
                    }
                    let mut l = log.lock().unwrap();
                    l.push_str(&line);
                    l.push('\n');
                    if l.len() > 16_000 {
                        let cut = l.len() - 8_000;
                        l.drain(..cut);
                    }
                }
            });
        }
        let mut tracks = Vec::new();
        let audio_err = |e: String, child: &mut Child| {
            let _ = child.kill();
            e
        };
        if self.settings.system_audio {
            match Track::start(
                self.work.join(format!("part{n:03}_system.wav")),
                true,
                self.settings.speaker.as_deref(),
                self.settings.system_volume,
            ) {
                Ok(t) => tracks.push(t),
                Err(e) => return Err(audio_err(e, &mut child)),
            }
        }
        if let Some(mic) = self.settings.microphone.clone() {
            match Track::start(
                self.work.join(format!("part{n:03}_mic.wav")),
                false,
                Some(&mic),
                self.settings.mic_volume,
            ) {
                Ok(t) => tracks.push(t),
                Err(e) => {
                    for t in &mut tracks {
                        let _ = t.finish();
                    }
                    return Err(audio_err(e, &mut child));
                }
            }
        }
        self.parts.push(Part {
            video,
            child: Some(child),
            tracks,
            first_frame,
            started: Instant::now(),
            ended: None,
            log,
        });
        Ok(())
    }

    /// The area being recorded.
    pub fn region(&self) -> Region {
        self.region
    }

    pub fn state(&self) -> State {
        if self.parts.last().is_some_and(|p| p.ended.is_none()) {
            State::Recording
        } else {
            State::Paused
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.parts
            .iter()
            .map(|p| p.ended.unwrap_or_else(Instant::now) - p.started)
            .sum()
    }

    pub fn levels(&self) -> (f32, f32) {
        let mut out = (0.0, 0.0);
        if let Some(p) = self.parts.last().filter(|p| p.ended.is_none()) {
            for t in &p.tracks {
                if t.loopback {
                    out.0 = t.level();
                } else {
                    out.1 = t.level();
                }
            }
        }
        out
    }

    /// The size written so far.
    pub fn bytes(&self) -> u64 {
        self.parts
            .iter()
            .filter_map(|p| p.video.metadata().ok())
            .map(|m| m.len())
            .sum()
    }

    /// ffmpeg ended by itself (a screen went away, an encoder failed): why.
    pub fn failed(&mut self) -> Option<String> {
        let p = self.parts.last_mut().filter(|p| p.ended.is_none())?;
        let status = p.child.as_mut()?.try_wait().ok()??;
        if status.success() {
            return None;
        }
        let log = p.log.lock().unwrap().clone();
        let tail: Vec<&str> = log.lines().rev().take(3).collect();
        Some(format!(
            "The recording stopped: {}",
            tail.into_iter().rev().collect::<Vec<_>>().join(" ")
        ))
    }

    pub fn pause(&mut self) -> Result<(), String> {
        let Some(p) = self.parts.last_mut().filter(|p| p.ended.is_none()) else {
            return Ok(());
        };
        p.ended = Some(Instant::now());
        if let Some(mut child) = p.child.take() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q");
            }
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        for t in &mut p.tracks {
            t.finish()?;
        }
        Ok(())
    }

    /// Record `region` (the same size, moved) from now on: the part under way ends and the next
    /// starts there, joined into one video at the end.
    pub fn move_to(&mut self, region: Region) -> Result<(), String> {
        if region == self.region {
            return Ok(());
        }
        let recording = self.state() == State::Recording;
        if recording {
            self.pause()?;
        }
        self.region = region;
        if recording {
            self.open_part()?;
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), String> {
        if self.state() == State::Paused {
            self.open_part()?;
        }
        Ok(())
    }

    /// Stop, add the sound to each part and join them: the file written.
    pub fn stop(mut self) -> Result<PathBuf, String> {
        self.pause()?;
        let ffmpeg = self.ffmpeg.clone();
        let mut done = Vec::new();
        for (i, p) in self.parts.iter().enumerate() {
            if !p.video.metadata().is_ok_and(|m| m.len() > 0) {
                continue;
            }
            let first = p.first_frame.lock().unwrap().unwrap_or(p.started);
            let wanted = p.ended.map(|e| (e.saturating_duration_since(first)).as_secs_f64());
            let probed = probe_length(&ffmpeg, &p.video);
            let length = [probed, wanted].into_iter().flatten().filter(|v| *v > 0.0).reduce(f64::min);
            let tracks: Vec<PartTrack> = p
                .tracks
                .iter()
                .filter(|t| t.path.metadata().is_ok_and(|m| m.len() > 44))
                .map(|t| {
                    let at = t.first.lock().unwrap().unwrap_or(first);
                    let offset = if at >= first {
                        (at - first).as_secs_f64()
                    } else {
                        -(first - at).as_secs_f64()
                    };
                    PartTrack { path: t.path.clone(), offset, volume: t.volume }
                })
                .collect();
            let out = self.work.join(format!("done{i:03}.mkv"));
            run(&mux_command(&ffmpeg, &p.video, &tracks, &out, length), "Adding the sound")?;
            done.push(out);
        }
        if done.is_empty() {
            return Err("Nothing was recorded".into());
        }
        let ext = if self.settings.container.eq_ignore_ascii_case("MKV") { "mkv" } else { "mp4" };
        let target = unique(&self.settings.output_dir.join(format!("{}.{ext}", self.stem)));
        let list = self.work.join("parts.txt");
        std::fs::write(&list, audio::concat_list(&done)).map_err(|e| e.to_string())?;
        run(&join_command(&ffmpeg, &list, &target), "Making the video file")?;
        let _ = std::fs::remove_dir_all(&self.work);
        Ok(target)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pause();
    }
}

fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_owned();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

fn run(cmd: &[String], what: &str) -> Result<(), String> {
    let out = quiet(Command::new(&cmd[0]).args(&cmd[1..]))
        .output()
        .map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().rev().take(3).collect();
    Err(format!("{what} failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings { output_dir: "out".into(), ..Settings::default() }
    }

    #[test]
    fn regions_are_clamped_and_even() {
        let b = Region { x: 0, y: 0, w: 1920, h: 1080 };
        assert_eq!(normalize(Region { x: 1900, y: -5, w: 101, h: 33 }, Some(b)), Region { x: 1856, y: 0, w: 64, h: 64 });
        assert_eq!(normalize(Region { x: 100, y: 100, w: -51, h: 201 }, None), Region { x: 49, y: 100, w: 64, h: 200 });
    }

    #[test]
    fn output_is_scaled_down_only() {
        let r = Region { x: 0, y: 0, w: 2560, h: 1440 };
        assert_eq!(output_size(r, "1080p"), (1920, 1080));
        assert_eq!(output_size(Region { h: 720, w: 1280, ..r }, "1080p"), (1280, 720));
    }

    #[test]
    fn gdigrab_capture_of_a_region() {
        let r = Region { x: 10, y: 20, w: 640, h: 480 };
        let c = capture_command(&settings(), r, Path::new("p.mkv"), Engine::Gdigrab, "x264");
        let s = c.join(" ");
        assert!(s.contains("-f gdigrab"));
        assert!(s.contains("-offset_x 10 -offset_y 20 -video_size 640x480 -i desktop"));
        assert!(s.contains("[0:v]format=yuv420p[vout]"));
        assert!(s.contains("-c:v libx264 -preset veryfast -crf 18 -g 60"));
        assert!(s.ends_with("-f matroska p.mkv"));
    }

    #[test]
    fn ddagrab_with_a_webcam() {
        let mut s = settings();
        s.webcam = Some("Cam".into());
        let r = Region { x: 1930, y: 10, w: 1280, h: 720 };
        let c = capture_command(&s, r, Path::new("p.mkv"), Engine::Ddagrab { output: 1, origin: (1920, 0) }, "nvenc");
        let j = c.join(" ");
        assert!(j.contains("ddagrab=output_idx=1:framerate=30:draw_mouse=1:offset_x=10:offset_y=10:video_size=1280x720"));
        assert!(j.contains("video=Cam"));
        assert!(j.contains("[0:v]hwdownload,format=bgra[screen];[1:v]scale=230:-2[cam];[screen][cam]overlay=W-w-14:H-h-14"));
    }

    #[test]
    fn the_mux_lines_up_and_cuts() {
        let tracks = [
            PartTrack { path: "s.wav".into(), offset: -0.2, volume: 1.0 },
            PartTrack { path: "m.wav".into(), offset: 0.1, volume: 1.0 },
        ];
        let c = mux_command(Path::new("ffmpeg"), Path::new("v.mkv"), &tracks, Path::new("o.mkv"), Some(5.0));
        let g = &c[c.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert_eq!(
            g,
            "[1:a]atrim=start=0.200,asetpts=PTS-STARTPTS,aresample=48000[a1];[2:a]adelay=100:all=1,aresample=48000[a2];\
             [a1][a2]amix=inputs=2:duration=longest:normalize=0,apad=whole_dur=5.000[aout]"
        );
        assert!(c.windows(2).any(|w| w[0] == "-t" && w[1] == "5.000"));
        let silent = mux_command(Path::new("ffmpeg"), Path::new("v.mkv"), &[], Path::new("o.mkv"), None);
        assert!(!silent.iter().any(|a| a == "-t" || a.contains("apad")));
    }

    #[test]
    fn the_first_frame_is_read_from_either_clock() {
        let now = Instant::now();
        let at = capture_start("  Duration: N/A, start: 1000.500000, bitrate: N/A", 1001.0, now, 5.0).unwrap();
        assert_eq!((now - at).as_millis(), 500);
        let at = capture_start("Duration: N/A, start: 4.000000, bitrate", 99999.0, now, 5.0).unwrap();
        assert_eq!((now - at).as_millis(), 1000);
        assert!(capture_start("no start here", 1.0, now, 1.0).is_none());
    }

    #[test]
    fn dshow_devices_in_both_formats() {
        let new = "[dshow @ 0] \"Integrated Camera\" (video)\n[dshow @ 0]   Alternative name \"@device\"\n[dshow @ 0] \"Mic\" (audio)\n";
        assert_eq!(parse_dshow_video(new), ["Integrated Camera"]);
        let old = "[dshow] DirectShow video devices\n[dshow]  \"USB Cam\"\n[dshow] DirectShow audio devices\n[dshow]  \"Mic\"\n";
        assert_eq!(parse_dshow_video(old), ["USB Cam"]);
    }
}
