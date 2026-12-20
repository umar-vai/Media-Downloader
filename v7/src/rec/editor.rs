//! The media editor's engine (Media Downloader's own, from version 6's `media_editor_engine.py`):
//! what a file is (length, video, sound, size), and the ffmpeg commands for a preview frame and
//! for the export: cut (one stretch, or a cut list whose pieces are joined), crop, flip, rotate,
//! colour, speed, size, volume and fades.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const CROP_PRESETS: [(&str, Option<(u32, u32)>); 11] = [
    ("Original", None),
    ("Custom", None),
    ("16:9", Some((16, 9))),
    ("9:16", Some((9, 16))),
    ("1:1", Some((1, 1))),
    ("4:5", Some((4, 5))),
    ("4:3", Some((4, 3))),
    ("3:4", Some((3, 4))),
    ("3:2", Some((3, 2))),
    ("2:3", Some((2, 3))),
    ("21:9", Some((21, 9))),
];
/// The output's short side, never more than the source's.
pub const RESOLUTIONS: [(&str, u32); 7] = [
    ("Original", 0),
    ("2160p", 2160),
    ("1440p", 1440),
    ("1080p", 1080),
    ("720p", 720),
    ("480p", 480),
    ("360p", 360),
];
pub const ROTATIONS: [&str; 4] = ["0°", "90°", "180°", "270°"];
pub const QUALITIES: [&str; 3] = ["High", "Balanced", "Small"];
pub const SPEED_LIMITS: (f64, f64) = (0.25, 4.0);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaInfo {
    pub duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// A crop box, in source pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// A stretch of the source kept in the export; a gap is kept black and silent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub start: f64,
    pub end: f64,
    pub gap: bool,
}

/// Every edit, as the editor's controls set them.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub start: f64,
    pub end: f64,
    /// The cut list, if the selection was split or pieces were removed.
    pub pieces: Option<Vec<Piece>>,
    pub crop_preset: String,
    pub custom_crop: Option<Crop>,
    pub rotate: String,
    pub flip_h: bool,
    pub flip_v: bool,
    /// -100 to 100, 0 unchanged.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub speed: f64,
    pub mute: bool,
    pub volume_percent: f32,
    pub fade_in: f64,
    pub fade_out: f64,
    pub quality: String,
    pub resolution: String,
}

impl Edit {
    pub fn new(info: &MediaInfo) -> Self {
        Edit {
            start: 0.0,
            end: info.duration,
            pieces: None,
            crop_preset: "Original".into(),
            custom_crop: None,
            rotate: "0°".into(),
            flip_h: false,
            flip_v: false,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            speed: 1.0,
            mute: false,
            volume_percent: 100.0,
            fade_in: 0.0,
            fade_out: 0.0,
            quality: "High".into(),
            resolution: "Original".into(),
        }
    }
}

pub fn even(v: u32) -> u32 {
    let v = v.max(2);
    v - v % 2
}

pub fn format_time(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let (h, rem) = (ms / 3_600_000, ms % 3_600_000);
    let (m, rem) = (rem / 60_000, rem % 60_000);
    let (s, ms) = (rem / 1000, rem % 1000);
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{m:02}:{s:02}.{ms:03}")
    }
}

/// `SS`, `MM:SS` or `HH:MM:SS` (with fractions).
#[allow(dead_code)] // for typed times, as version 6 had
pub fn parse_time(text: &str) -> Result<f64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Time cannot be empty.".into());
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return Err("Use SS, MM:SS or HH:MM:SS.".into());
    }
    let mut total = 0.0;
    for p in &parts {
        let n: f64 = p.trim().parse().map_err(|_| "Invalid time value.".to_owned())?;
        total = total * 60.0 + n;
    }
    Ok(total.max(0.0))
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// What ffmpeg says about `path`.
pub fn probe(ffmpeg: &Path, path: &Path) -> Result<MediaInfo, String> {
    let out = quiet(Command::new(ffmpeg).args(["-nostdin", "-hide_banner", "-i"]).arg(path))
        .output()
        .map_err(|e| e.to_string())?;
    parse_probe(&String::from_utf8_lossy(&out.stderr))
}

pub fn parse_probe(text: &str) -> Result<MediaInfo, String> {
    let duration = text
        .find("Duration:")
        .and_then(|at| {
            let s = &text[at + 9..];
            let mut it = s.trim_start().split(|c| c == ',' || c == ' ').next()?.split(':');
            let h: f64 = it.next()?.parse().ok()?;
            let m: f64 = it.next()?.parse().ok()?;
            let sec: f64 = it.next()?.parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + sec)
        })
        .unwrap_or(0.0);
    if duration <= 0.0 {
        return Err("Could not read the media's length.".into());
    }
    let video = text
        .lines()
        .find(|l| l.contains(" Video: ") && !l.to_lowercase().contains("attached pic"))
        .unwrap_or("");
    let has_audio = text.lines().any(|l| l.contains(" Audio: "));
    let (mut width, mut height) = (0, 0);
    for word in video.split(|c: char| c == ',' || c == ' ' || c == '[') {
        if let Some((w, h)) = word.split_once('x')
            && w.len() >= 2
            && h.len() >= 2
            && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
        {
            width = w;
            height = h;
            break;
        }
    }
    let fps = video
        .find(" fps")
        .and_then(|at| video[..at].rsplit(' ').next()?.parse().ok())
        .unwrap_or(0.0);
    Ok(MediaInfo { duration, has_video: !video.is_empty(), has_audio, width, height, fps })
}

pub fn crop_ratio(preset: &str) -> Option<f64> {
    CROP_PRESETS
        .iter()
        .find(|(n, _)| *n == preset)
        .and_then(|(_, r)| r.map(|(w, h)| w as f64 / h as f64))
}

/// The largest box of `ratio` that fits the frame, centred.
pub fn centered_crop(info: &MediaInfo, ratio: f64) -> Crop {
    let (w, h) = if info.width as f64 / info.height as f64 > ratio {
        let h = even(info.height);
        (even((h as f64 * ratio) as u32), h)
    } else {
        let w = even(info.width);
        (w, even((w as f64 / ratio) as u32))
    };
    Crop { x: info.width.saturating_sub(w) / 2, y: info.height.saturating_sub(h) / 2, w, h }
}

pub fn compute_crop(info: &MediaInfo, preset: &str, custom: Option<Crop>) -> Result<Option<Crop>, String> {
    if !info.has_video || preset == "Original" {
        return Ok(None);
    }
    if info.width == 0 || info.height == 0 {
        return Err("The video's size could not be read.".into());
    }
    if let Some(c) = custom {
        let c = Crop { w: even(c.w), h: even(c.h), ..c };
        if c.x + c.w > info.width || c.y + c.h > info.height {
            return Err("The crop is outside the picture.".into());
        }
        return Ok(Some(c));
    }
    if preset == "Custom" {
        return Err("Draw the crop box on the picture first.".into());
    }
    Ok(crop_ratio(preset).map(|r| centered_crop(info, r)))
}

/// ffmpeg's `eq` for sliders from -100 to 100.
pub fn color_filter(brightness: f32, contrast: f32, saturation: f32) -> Option<String> {
    let c = |v: f32| v.clamp(-100.0, 100.0);
    let (b, ct, s) = (c(brightness), c(contrast), c(saturation));
    if b == 0.0 && ct == 0.0 && s == 0.0 {
        return None;
    }
    let mut parts = Vec::new();
    if b != 0.0 {
        parts.push(format!("brightness={:.3}", b / 100.0 * 0.3));
    }
    if ct != 0.0 {
        parts.push(format!("contrast={:.3}", 1.0 + ct / 100.0 * if ct > 0.0 { 1.0 } else { 0.7 }));
    }
    if s != 0.0 {
        parts.push(format!("saturation={:.3}", 1.0 + s / 100.0));
    }
    Some(format!("eq={}", parts.join(":")))
}

pub fn rotate_filters(rotate: &str) -> Vec<String> {
    match rotate {
        "90°" => vec!["transpose=1".into()],
        "180°" => vec!["hflip".into(), "vflip".into()],
        "270°" => vec!["transpose=2".into()],
        _ => vec![],
    }
}

pub fn output_dimensions(info: &MediaInfo, crop: Option<Crop>, rotate: &str, resolution: &str) -> (u32, u32) {
    let (mut w, mut h) = crop.map_or((info.width, info.height), |c| (c.w, c.h));
    if rotate == "90°" || rotate == "270°" {
        std::mem::swap(&mut w, &mut h);
    }
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let target = RESOLUTIONS.iter().find(|(n, _)| *n == resolution).map_or(0, |(_, t)| *t);
    let short = w.min(h);
    let (mut fw, mut fh) = (w as f64, h as f64);
    if target > 0 && target < short {
        let scale = target as f64 / short as f64;
        fw *= scale;
        fh *= scale;
    }
    (even(fw.round() as u32), even(fh.round() as u32))
}

/// Crop, flip, rotate, colour (the live preview's order), then speed and size.
pub fn video_filters(info: &MediaInfo, e: &Edit, preview: Option<(u32, u32)>) -> Result<Vec<String>, String> {
    let mut f = Vec::new();
    let crop = compute_crop(info, &e.crop_preset, e.custom_crop)?;
    if let Some(c) = crop {
        f.push(format!("crop={}:{}:{}:{}", c.w, c.h, c.x, c.y));
    }
    if e.flip_h {
        f.push("hflip".into());
    }
    if e.flip_v {
        f.push("vflip".into());
    }
    f.extend(rotate_filters(&e.rotate));
    if let Some(c) = color_filter(e.brightness, e.contrast, e.saturation) {
        f.push(c);
    }
    if preview.is_none() && (e.speed - 1.0).abs() > 0.0001 {
        f.push(format!("setpts=PTS/{}", fmt_g(e.speed)));
    }
    match preview {
        Some((w, h)) => f.push(format!("scale={w}:{h}:force_original_aspect_ratio=decrease")),
        None => {
            let (ow, oh) = output_dimensions(info, crop, &e.rotate, &e.resolution);
            let scaled = RESOLUTIONS.iter().any(|(n, t)| *n == e.resolution && *t > 0);
            if scaled && ow > 0 && oh > 0 {
                f.push(format!("scale={ow}:{oh}:flags=lanczos"));
            } else {
                f.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".into());
            }
        }
    }
    Ok(f)
}

/// The preview's picture at an exact size that fits `fit`, and that size. `raw` is the source as
/// it is (only the colour changed), for drawing the crop box on.
pub fn preview_filters(info: &MediaInfo, e: &Edit, fit: (u32, u32), raw: bool) -> Result<(Vec<String>, (u32, u32)), String> {
    let mut f = Vec::new();
    let (w, h) = if raw {
        (info.width, info.height)
    } else {
        let crop = compute_crop(info, &e.crop_preset, e.custom_crop)?;
        if let Some(c) = crop {
            f.push(format!("crop={}:{}:{}:{}", c.w, c.h, c.x, c.y));
        }
        if e.flip_h {
            f.push("hflip".into());
        }
        if e.flip_v {
            f.push("vflip".into());
        }
        f.extend(rotate_filters(&e.rotate));
        output_dimensions(info, crop, &e.rotate, "Original")
    };
    if let Some(c) = color_filter(e.brightness, e.contrast, e.saturation) {
        f.push(c);
    }
    if w == 0 || h == 0 {
        return Err("The video's size could not be read.".into());
    }
    let scale = (fit.0 as f64 / w as f64).min(fit.1 as f64 / h as f64).min(1.0);
    let size = (even((w as f64 * scale) as u32), even((h as f64 * scale) as u32));
    f.push(format!("scale={}:{}", size.0, size.1));
    Ok((f, size))
}

/// A frame rate for ffmpeg's `fps=`, as short as it goes.
pub fn format_fps(v: f64) -> String {
    fmt_g(v)
}

/// A number as Python's `{:g}` writes it (no trailing zeros).
fn fmt_g(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `atempo` steps for any speed, each within 0.5 to 2.
pub fn atempo_chain(speed: f64) -> Vec<String> {
    let speed = speed.clamp(SPEED_LIMITS.0, SPEED_LIMITS.1);
    if (speed - 1.0).abs() <= 0.0001 {
        return vec![];
    }
    let mut steps = Vec::new();
    let mut rest = speed;
    while rest > 2.0 + 1e-9 {
        steps.push("atempo=2".to_owned());
        rest /= 2.0;
    }
    while rest < 0.5 - 1e-9 {
        steps.push("atempo=0.5".to_owned());
        rest /= 0.5;
    }
    if (rest - 1.0).abs() > 0.0001 {
        steps.push(format!("atempo={}", fmt_g(rest)));
    }
    steps
}

pub fn audio_filters(speed: f64, volume_percent: f32, fade_in: f64, fade_out: f64, out_len: f64) -> Vec<String> {
    let mut f = atempo_chain(speed);
    let volume = volume_percent.max(0.0) / 100.0;
    if (volume - 1.0).abs() > 0.0001 {
        f.push(format!("volume={volume:.3}"));
    }
    if fade_in > 0.0 {
        f.push(format!("afade=t=in:st=0:d={:.3}", fade_in.min(out_len)));
    }
    if fade_out > 0.0 {
        f.push(format!(
            "afade=t=out:st={:.3}:d={:.3}",
            (out_len - fade_out).max(0.0),
            fade_out.min(out_len)
        ));
    }
    f
}

fn video_codec(quality: &str) -> Vec<String> {
    let crf = match quality {
        "Balanced" => "23",
        "Small" => "28",
        _ => "18",
    };
    ["-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-pix_fmt", "yuv420p"].map(String::from).to_vec()
}

fn audio_only_codec(output: &Path) -> Vec<String> {
    let ext = output.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp3" => vec!["-c:a".into(), "libmp3lame".into(), "-b:a".into(), "192k".into()],
        "m4a" => vec!["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()],
        "wav" => vec!["-c:a".into(), "pcm_s16le".into()],
        _ => vec![],
    }
}

fn faststart(output: &Path) -> bool {
    output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
}

/// The export's ffmpeg command, and the output's length (for its progress).
pub fn export_command(ffmpeg: &Path, path: &Path, output: &Path, info: &MediaInfo, e: &Edit) -> Result<(Vec<String>, f64), String> {
    let mut start = e.start;
    let mut end = e.end;
    if let Some(pieces) = &e.pieces {
        if pieces.is_empty() {
            return Err("Nothing is left to export: every part was deleted.".into());
        }
        if pieces.len() > 1 || pieces[0].gap {
            return concat_export(ffmpeg, path, output, info, e, pieces);
        }
        start = pieces[0].start;
        end = pieces[0].end;
    }
    let clip = (end - start).max(0.001);
    let out_len = clip / e.speed.max(0.01);
    let mut c: Vec<String> = vec![ffmpeg.display().to_string()];
    c.extend(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss"].map(String::from));
    c.extend([format!("{start:.3}"), "-t".into(), format!("{clip:.3}"), "-i".into(), path.display().to_string()]);
    if info.has_video {
        c.extend(["-map".into(), "0:v:0".into(), "-vf".into(), video_filters(info, e, None)?.join(",")]);
        c.extend(video_codec(&e.quality));
        if info.has_audio && !e.mute {
            let af = audio_filters(e.speed, e.volume_percent, e.fade_in, e.fade_out, out_len);
            c.extend(["-map".into(), "0:a:0?".into()]);
            if !af.is_empty() {
                c.extend(["-af".into(), af.join(",")]);
            }
            c.extend(["-c:a", "aac", "-b:a", "192k"].map(String::from));
        } else {
            c.push("-an".into());
        }
        if faststart(output) {
            c.extend(["-movflags".into(), "+faststart".into()]);
        }
    } else {
        let af = audio_filters(e.speed, if e.mute { 0.0 } else { e.volume_percent }, e.fade_in, e.fade_out, out_len);
        if !af.is_empty() {
            c.extend(["-af".into(), af.join(",")]);
        }
        c.extend(audio_only_codec(output));
    }
    c.extend(["-progress", "pipe:1", "-nostats"].map(String::from));
    c.push(output.display().to_string());
    Ok((c, out_len))
}

/// A cut list's export: every piece trimmed out of one input and joined.
fn concat_export(ffmpeg: &Path, path: &Path, output: &Path, info: &MediaInfo, e: &Edit, pieces: &[Piece]) -> Result<(Vec<String>, f64), String> {
    let first = pieces.iter().map(|p| p.start).fold(f64::MAX, f64::min);
    let last = pieces.iter().map(|p| p.end).fold(f64::MIN, f64::max);
    let joined: f64 = pieces.iter().map(|p| p.end - p.start).sum();
    let out_len = joined / e.speed.max(0.01);
    let mut c: Vec<String> = vec![ffmpeg.display().to_string()];
    c.extend(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss"].map(String::from));
    c.extend([
        format!("{first:.3}"),
        "-t".into(),
        format!("{:.3}", (last - first).max(0.001)),
        "-i".into(),
        path.display().to_string(),
    ]);
    let use_video = info.has_video;
    let use_audio = info.has_audio && !(e.mute && use_video);
    let mut graph = Vec::new();
    let mut labels = String::new();
    for (i, p) in pieces.iter().enumerate() {
        let a = (p.start - first).max(0.0);
        let b = (p.end - first).max(a + 0.001);
        if use_video {
            let mut chain = format!("[0:v:0]trim=start={a:.3}:end={b:.3},setpts=PTS-STARTPTS");
            if p.gap {
                chain.push_str(",drawbox=x=0:y=0:w=iw:h=ih:color=black:t=fill");
            }
            graph.push(format!("{chain}[v{i}]"));
            labels.push_str(&format!("[v{i}]"));
        }
        if use_audio {
            let mut chain = format!("[0:a:0]atrim=start={a:.3}:end={b:.3},asetpts=PTS-STARTPTS");
            if p.gap {
                chain.push_str(",volume=0");
            }
            graph.push(format!("{chain}[a{i}]"));
            labels.push_str(&format!("[a{i}]"));
        }
    }
    let mut outs = String::new();
    if use_video {
        outs.push_str("[vj]");
    }
    if use_audio {
        outs.push_str("[aj]");
    }
    graph.push(format!(
        "{labels}concat=n={}:v={}:a={}{outs}",
        pieces.len(),
        use_video as u8,
        use_audio as u8
    ));
    if use_video {
        graph.push(format!("[vj]{}[vout]", video_filters(info, e, None)?.join(",")));
    }
    if use_audio {
        let vol = if e.mute && !use_video { 0.0 } else { e.volume_percent };
        let af = audio_filters(e.speed, vol, e.fade_in, e.fade_out, out_len);
        graph.push(format!("[aj]{}[aout]", if af.is_empty() { "anull".to_owned() } else { af.join(",") }));
    }
    c.extend(["-filter_complex".into(), graph.join(";")]);
    if use_video {
        c.extend(["-map".into(), "[vout]".into()]);
        c.extend(video_codec(&e.quality));
        if use_audio {
            c.extend(["-map", "[aout]", "-c:a", "aac", "-b:a", "192k"].map(String::from));
        } else {
            c.push("-an".into());
        }
        if faststart(output) {
            c.extend(["-movflags".into(), "+faststart".into()]);
        }
    } else {
        c.extend(["-map".into(), "[aout]".into()]);
        c.extend(audio_only_codec(output));
    }
    c.extend(["-progress", "pipe:1", "-nostats"].map(String::from));
    c.push(output.display().to_string());
    Ok((c, out_len))
}

/// One frame at `position`, edited and fitted into `size`, as a PNG.
pub fn preview_frame(ffmpeg: &Path, path: &Path, position: f64, filters: &[String]) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-ss", &format!("{:.3}", position.max(0.0)), "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-frames:v", "1", "-an", "-threads", "1"]);
    if !filters.is_empty() {
        cmd.args(["-vf", &filters.join(",")]);
    }
    cmd.args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"]);
    let out = quiet(&mut cmd).output().map_err(|e| e.to_string())?;
    if !out.status.success() || out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().last().unwrap_or("The frame couldn't be shown").to_owned());
    }
    Ok(out.stdout)
}

/// One edited frame saved as an image (PNG or JPG, by its name).
pub fn frame_export_command(ffmpeg: &Path, path: &Path, output: &Path, position: f64, filters: &[String]) -> Vec<String> {
    let mut c: Vec<String> = vec![ffmpeg.display().to_string()];
    c.extend(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss"].map(String::from));
    c.extend([format!("{:.3}", position.max(0.0)), "-i".into(), path.display().to_string()]);
    c.extend(["-map", "0:v:0", "-frames:v", "1", "-an"].map(String::from));
    if !filters.is_empty() {
        c.extend(["-vf".into(), filters.join(",")]);
    }
    if output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
    {
        c.extend(["-q:v".into(), "2".into()]);
    }
    c.push(output.display().to_string());
    c
}

/// The export's file: beside the source, "<name> (edited).<ext>", not taken.
pub fn export_path(source: &Path, ext: &str) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let dir = source.parent().unwrap_or(Path::new("."));
    let first = dir.join(format!("{stem} (edited).{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} (edited {n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

/// ffmpeg's `out_time_ms=` / `out_time_us=` progress lines: seconds done.
pub fn progress_seconds(line: &str) -> Option<f64> {
    let v = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms="))?;
    v.trim().parse::<f64>().ok().map(|us| us / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hd() -> MediaInfo {
        MediaInfo { duration: 60.0, has_video: true, has_audio: true, width: 1920, height: 1080, fps: 30.0 }
    }

    #[test]
    fn probe_reads_length_size_and_streams() {
        let text = "  Duration: 00:01:02.50, start: 0.000000, bitrate: 1 kb/s\n    Stream #0:0[0x1](und): Video: h264 (High), yuv420p(tv), 1280x720 [SAR 1:1 DAR 16:9], 30 fps, 30 tbr\n    Stream #0:1: Audio: aac, 48000 Hz, stereo\n";
        let i = parse_probe(text).unwrap();
        assert_eq!((i.duration, i.width, i.height, i.fps), (62.5, 1280, 720, 30.0));
        assert!(i.has_video && i.has_audio);
        assert!(parse_probe("nothing").is_err());
    }

    #[test]
    fn times_are_written_and_read() {
        assert_eq!(format_time(62.5), "01:02.500");
        assert_eq!(format_time(3723.004), "01:02:03.004");
        assert_eq!(parse_time("1:02.5").unwrap(), 62.5);
        assert_eq!(parse_time("1:00:00").unwrap(), 3600.0);
        assert!(parse_time("a").is_err());
    }

    #[test]
    fn a_ratio_crop_is_centred_and_even() {
        assert_eq!(compute_crop(&hd(), "1:1", None).unwrap(), Some(Crop { x: 420, y: 0, w: 1080, h: 1080 }));
        assert_eq!(compute_crop(&hd(), "9:16", None).unwrap(), Some(Crop { x: 657, y: 0, w: 606, h: 1080 }));
        assert!(compute_crop(&hd(), "Custom", None).is_err());
    }

    #[test]
    fn speeds_become_atempo_steps() {
        assert_eq!(atempo_chain(4.0), ["atempo=2", "atempo=2"]);
        assert_eq!(atempo_chain(0.25), ["atempo=0.5", "atempo=0.5"]);
        assert_eq!(atempo_chain(1.5), ["atempo=1.5"]);
        assert!(atempo_chain(1.0).is_empty());
    }

    #[test]
    fn a_simple_export() {
        let mut e = Edit::new(&hd());
        e.start = 5.0;
        e.end = 15.0;
        e.rotate = "90°".into();
        e.speed = 2.0;
        e.resolution = "720p".into();
        let (c, len) = export_command(Path::new("ffmpeg"), Path::new("in.mp4"), Path::new("out.mp4"), &hd(), &e).unwrap();
        assert_eq!(len, 5.0);
        let j = c.join(" ");
        assert!(j.contains("-ss 5.000 -t 10.000 -i in.mp4"));
        assert!(j.contains("-vf transpose=1,setpts=PTS/2,scale=720:1280:flags=lanczos"));
        assert!(j.contains("-af atempo=2"));
        assert!(j.contains("-movflags +faststart"));
    }

    #[test]
    fn a_cut_list_is_joined() {
        let mut e = Edit::new(&hd());
        e.pieces = Some(vec![
            Piece { start: 10.0, end: 12.0, gap: false },
            Piece { start: 20.0, end: 21.0, gap: true },
        ]);
        let (c, len) = export_command(Path::new("ffmpeg"), Path::new("in.mp4"), Path::new("o.mp4"), &hd(), &e).unwrap();
        assert_eq!(len, 3.0);
        let g = &c[c.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert!(g.starts_with("[0:v:0]trim=start=0.000:end=2.000,setpts=PTS-STARTPTS[v0];"));
        assert!(g.contains("[0:v:0]trim=start=10.000:end=11.000,setpts=PTS-STARTPTS,drawbox=x=0:y=0:w=iw:h=ih:color=black:t=fill[v1]"));
        assert!(g.contains("[v0][a0][v1][a1]concat=n=2:v=1:a=1[vj][aj]"));
        assert!(g.ends_with("[aj]anull[aout]"));
    }

    #[test]
    fn colour_sliders() {
        assert_eq!(color_filter(0.0, 0.0, 0.0), None);
        assert_eq!(
            color_filter(50.0, -100.0, 20.0).unwrap(),
            "eq=brightness=0.150:contrast=0.300:saturation=1.200"
        );
    }

    #[test]
    fn the_preview_fits_its_box_exactly() {
        let mut e = Edit::new(&hd());
        let (f, size) = preview_filters(&hd(), &e, (640, 640), false).unwrap();
        assert_eq!(size, (640, 360));
        assert_eq!(f.last().unwrap(), "scale=640:360");
        e.rotate = "90°".into();
        e.custom_crop = Some(Crop { x: 0, y: 0, w: 1080, h: 1080 });
        e.crop_preset = "Custom".into();
        assert_eq!(preview_filters(&hd(), &e, (500, 300), false).unwrap().1, (300, 300));
        // The crop box is drawn on the whole picture, not cropped or turned.
        let (f, size) = preview_filters(&hd(), &e, (960, 960), true).unwrap();
        assert_eq!((f.len(), size), (1, (960, 540)));
    }

    #[test]
    fn progress_lines() {
        assert_eq!(progress_seconds("out_time_us=2500000"), Some(2.5));
        assert_eq!(progress_seconds("frame=10"), None);
    }
}
