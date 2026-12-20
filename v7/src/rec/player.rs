//! The media editor's playback: the timeline played from a moment on, picture and sound.
//!
//! Each clip is read by an ffmpeg of its own (one for the picture as raw RGBA frames at the
//! preview's size, one for the sound as 32-bit float samples), one clip after the other; a gap
//! is silence, and black on screen. The sound is the clock: the time shown is how much of it the
//! speakers have played, so the picture never drifts from it. With no sound (or no device to play
//! it on), the wall clock is.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// A stretch of the timeline to play: the source from `src` for `len` seconds, at `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub at: f64,
    pub src: f64,
    pub len: f64,
    pub gap: bool,
}

/// The timeline's clips and gaps from `from` to `to`.
pub fn segments(tl: &super::timeline::Timeline, from: f64, to: f64) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut at = from;
    for c in &tl.clips {
        let (a, b) = (c.at.max(from), c.end().min(to));
        if b - a < 0.001 {
            continue;
        }
        if a > at + 0.001 {
            out.push(Segment { at, src: 0.0, len: a - at, gap: true });
        }
        out.push(Segment { at: a, src: c.src + (a - c.at), len: b - a, gap: false });
        at = b;
    }
    out
}

pub struct Frame {
    pub at: f64,
    pub rgba: Vec<u8>,
}

struct Sound {
    _stream: cpal::Stream,
    rate: u32,
    /// Sample frames the device has taken from us (silence while starved not counted).
    played: Arc<AtomicU64>,
}

pub struct Player {
    from: f64,
    to: f64,
    started: Instant,
    sound: Option<Sound>,
    frames: Option<mpsc::Receiver<Frame>>,
    next: Option<Frame>,
    stop: Arc<AtomicBool>,
    pub size: (u32, u32),
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn spawn(ffmpeg: &Path, file: &Path, seg: &Segment, tail: &[String]) -> Option<Child> {
    let mut c = Command::new(ffmpeg);
    c.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-ss", &format!("{:.3}", seg.src), "-t", &format!("{:.3}", seg.len), "-i"])
        .arg(file)
        .args(tail)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    quiet(&mut c).spawn().ok()
}

/// What to play, and how.
pub struct Request {
    pub ffmpeg: PathBuf,
    pub file: PathBuf,
    pub segments: Vec<Segment>,
    pub from: f64,
    pub to: f64,
    /// The picture's filters (ending in a scale to `size`), or `None` for a sound file.
    pub video: Option<(Vec<String>, (u32, u32))>,
    pub fps: f64,
    pub audio: bool,
    /// 0 is silent, 1 as recorded.
    pub gain: f32,
}

impl Player {
    pub fn start(r: Request) -> Player {
        let stop = Arc::new(AtomicBool::new(false));
        let size = r.video.as_ref().map_or((0, 0), |v| v.1);
        let frames = r.video.clone().map(|(filters, size)| {
            let (tx, rx) = mpsc::sync_channel::<Frame>(4);
            let (ff, file, segs, stop, fps) = (r.ffmpeg.clone(), r.file.clone(), r.segments.clone(), stop.clone(), r.fps);
            std::thread::spawn(move || {
                let bytes = size.0 as usize * size.1 as usize * 4;
                let vf = format!("fps={},{}", super::editor::format_fps(fps), filters.join(","));
                let tail: Vec<String> = ["-map", "0:v:0", "-an", "-vf", &vf, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"].map(String::from).to_vec();
                for seg in segs.iter().filter(|s| !s.gap) {
                    let Some(mut child) = spawn(&ff, &file, seg, &tail) else { return };
                    let mut out = child.stdout.take();
                    let mut k = 0u64;
                    let mut gone = false;
                    while let Some(o) = out.as_mut() {
                        if stop.load(Ordering::Relaxed) {
                            gone = true;
                            break;
                        }
                        let mut rgba = vec![0u8; bytes];
                        if o.read_exact(&mut rgba).is_err() {
                            break;
                        }
                        let at = seg.at + k as f64 / fps;
                        k += 1;
                        if tx.send(Frame { at, rgba }).is_err() {
                            gone = true;
                            break;
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    if gone {
                        return;
                    }
                }
            });
            rx
        });
        let sound = if r.audio { Self::sound(&r, stop.clone()) } else { None };
        Player { from: r.from, to: r.to, started: Instant::now(), sound, frames, next: None, stop, size }
    }

    /// The default speakers, fed by a thread that reads each clip's sound in turn.
    fn sound(r: &Request, stop: Arc<AtomicBool>) -> Option<Sound> {
        let dev = cpal::default_host().default_output_device()?;
        let config = dev.default_output_config().ok()?;
        let rate = config.sample_rate().0;
        let channels = config.channels().max(1) as usize;
        let format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let buffer = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let played = Arc::new(AtomicU64::new(0));
        let gain = r.gain.clamp(0.0, 3.0);
        macro_rules! output {
            ($t:ty, $conv:expr) => {{
                let (buffer, played) = (buffer.clone(), played.clone());
                dev.build_output_stream(
                    &stream_config,
                    move |data: &mut [$t], _: &cpal::OutputCallbackInfo| {
                        let mut b = buffer.lock().unwrap();
                        let real = b.len().min(data.len()) / channels * channels;
                        for (i, s) in data.iter_mut().enumerate() {
                            let v = if i < real { b.pop_front().unwrap_or(0.0) * gain } else { 0.0 };
                            *s = $conv(v.clamp(-1.0, 1.0));
                        }
                        played.fetch_add((real / channels) as u64, Ordering::Relaxed);
                    },
                    |e| crate::util::log(&format!("editor playback: {e}")),
                    None,
                )
            }};
        }
        let stream = match format {
            cpal::SampleFormat::F32 => output!(f32, |v: f32| v),
            cpal::SampleFormat::I16 => output!(i16, |v: f32| (v * 32767.0) as i16),
            cpal::SampleFormat::I32 => output!(i32, |v: f32| (v as f64 * 2_147_483_647.0) as i32),
            cpal::SampleFormat::U16 => output!(u16, |v: f32| (v * 32767.0 + 32768.0) as u16),
            _ => return None,
        }
        .ok()?;
        stream.play().ok()?;
        let (ff, file, segs) = (r.ffmpeg.clone(), r.file.clone(), r.segments.clone());
        let tail: Vec<String> = ["-map", "0:a:0", "-vn", "-ac", &channels.to_string(), "-ar", &rate.to_string(), "-f", "f32le", "pipe:1"]
            .map(String::from)
            .to_vec();
        std::thread::spawn(move || {
            let ahead = rate as usize * channels / 2; // keep half a second queued
            let push = |samples: &[f32]| -> bool {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return false;
                    }
                    let mut b = buffer.lock().unwrap();
                    if b.len() < ahead {
                        b.extend(samples.iter().copied());
                        return true;
                    }
                    drop(b);
                    std::thread::sleep(Duration::from_millis(8));
                }
            };
            for seg in &segs {
                let want = (seg.len * rate as f64).round() as usize * channels;
                let mut sent = 0usize;
                if !seg.gap
                    && let Some(mut child) = spawn(&ff, &file, seg, &tail)
                {
                    let mut out = child.stdout.take();
                    let mut raw = vec![0u8; 16 * 1024];
                    let mut carry: Vec<u8> = Vec::new();
                    while let Some(o) = out.as_mut() {
                        let n = match o.read(&mut raw) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        carry.extend_from_slice(&raw[..n]);
                        let whole = carry.len() / 4 * 4;
                        let samples: Vec<f32> = carry[..whole]
                            .chunks_exact(4)
                            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                            .take(want.saturating_sub(sent))
                            .collect();
                        carry.drain(..whole);
                        sent += samples.len();
                        if !push(&samples) {
                            let _ = child.kill();
                            return;
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                }
                // A gap, or a clip whose sound ends early: silence for the rest of it.
                while sent < want {
                    let n = (want - sent).min(4096);
                    if !push(&vec![0.0; n]) {
                        return;
                    }
                    sent += n;
                }
            }
        });
        Some(Sound { _stream: stream, rate, played })
    }

    /// Where playback is on the timeline now.
    pub fn now(&self) -> f64 {
        let t = match &self.sound {
            Some(s) => self.from + s.played.load(Ordering::Relaxed) as f64 / s.rate as f64,
            None => self.from + self.started.elapsed().as_secs_f64(),
        };
        t.min(self.to)
    }

    pub fn finished(&self) -> bool {
        self.now() >= self.to - 0.001
    }

    /// The newest frame due by `now`, if there is one not shown yet.
    pub fn frame(&mut self, now: f64) -> Option<Frame> {
        let rx = self.frames.as_ref()?;
        let mut due = None;
        loop {
            let f = match self.next.take() {
                Some(f) => f,
                None => match rx.try_recv() {
                    Ok(f) => f,
                    Err(_) => break,
                },
            };
            if f.at <= now + 0.005 {
                due = Some(f);
            } else {
                self.next = Some(f);
                break;
            }
        }
        due
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::super::timeline::Timeline;
    use super::*;

    #[test]
    fn segments_cover_the_gaps() {
        let mut t = Timeline::new(30.0);
        t.split(10.0);
        t.split(20.0);
        let mid = t.clips[1].id;
        t.delete(&[mid], false, false);
        let s = segments(&t, 5.0, 30.0);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], Segment { at: 5.0, src: 5.0, len: 5.0, gap: false });
        assert!(s[1].gap && s[1].at == 10.0 && s[1].len == 10.0);
        assert_eq!(s[2].src, 20.0);
    }
}
