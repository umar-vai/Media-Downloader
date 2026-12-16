//! The audio recorder's engine (Media Downloader's own, from version 6's
//! `audio_recorder_engine.py`): what the PC plays (WASAPI loopback of an output device: the
//! other side of a call) and the microphone, each into a WAV file of its own while recording.
//!
//! Pause closes the current segment and Resume opens a new one. Stop lines each segment's tracks
//! up by the time their first sample came, mixes them into one stereo WAV (ffmpeg), joins the
//! segments and writes what was asked for: WAV and/or MP3.
//!
//! A loopback device sends nothing while nothing plays; the writer fills that time with silence,
//! so a track never runs shorter than the wall clock.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// A segment shorter than this (a quick pause and resume) is dropped.
const MIN_SEGMENT: Duration = Duration::from_millis(50);

/// What to record, and where.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub output_dir: PathBuf,
    pub system_audio: bool,
    /// The output device to hear; `None` is the system's default.
    pub speaker: Option<String>,
    /// The microphone; `None` is no microphone.
    pub microphone: Option<String>,
    pub system_volume: f32,
    pub mic_volume: f32,
    pub save_wav: bool,
    pub save_mp3: bool,
    pub mp3_bitrate: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: crate::paths::home_dir()
                .unwrap_or_default()
                .join("Downloads")
                .join("Media Downloader")
                .join("Recordings"),
            system_audio: true,
            speaker: None,
            microphone: None,
            system_volume: 1.0,
            mic_volume: 1.0,
            save_wav: true,
            save_mp3: true,
            mp3_bitrate: 192,
        }
    }
}

pub const MP3_BITRATES: [u32; 4] = [128, 192, 256, 320];

/// The output devices (for loopback) and the microphones, by name.
pub fn devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let names = |it: Option<Box<dyn Iterator<Item = cpal::Device>>>| -> Vec<String> {
        it.map(|d| d.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default()
    };
    let outs = names(host.output_devices().ok().map(|d| Box::new(d) as Box<dyn Iterator<Item = _>>));
    let ins = names(host.input_devices().ok().map(|d| Box::new(d) as Box<dyn Iterator<Item = _>>));
    (outs, ins)
}

fn find(loopback: bool, name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    let list = if loopback {
        host.output_devices()
    } else {
        host.input_devices()
    }
    .map_err(|e| e.to_string())?;
    if let Some(name) = name {
        for d in list {
            if d.name().is_ok_and(|n| n == name) {
                return Ok(d);
            }
        }
    }
    if loopback {
        host.default_output_device()
    } else {
        host.default_input_device()
    }
    .ok_or_else(|| {
        if loopback {
            "No speaker or headset was found".to_owned()
        } else {
            "No microphone was found".to_owned()
        }
    })
}

/// One source being recorded into a WAV file.
pub struct Track {
    pub path: PathBuf,
    pub loopback: bool,
    pub volume: f32,
    /// When its first sample came.
    pub first: Arc<std::sync::Mutex<Option<Instant>>>,
    /// The loudest sample of the last moment, 0 to 1 (an f32's bits).
    level: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    stream: Option<cpal::Stream>,
    writer: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Track {
    pub fn start(path: PathBuf, loopback: bool, device: Option<&str>, volume: f32) -> Result<Self, String> {
        let dev = find(loopback, device)?;
        let config = if loopback {
            dev.default_output_config()
        } else {
            dev.default_input_config()
        }
        .map_err(|e| e.to_string())?;
        let rate = config.sample_rate().0;
        let channels = config.channels();
        let format = config.sample_format();
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let level = Arc::new(AtomicU32::new(0));
        let first = Arc::new(std::sync::Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let err_fn = |e| crate::util::log(&format!("audio stream: {e}"));
        let stream_config: cpal::StreamConfig = config.into();
        macro_rules! input {
            ($t:ty, $conv:expr) => {{
                let tx = tx.clone();
                let level = level.clone();
                let first = first.clone();
                dev.build_input_stream(
                    &stream_config,
                    move |data: &[$t], _: &cpal::InputCallbackInfo| {
                        let block: Vec<f32> = data.iter().map(|s| $conv(*s)).collect();
                        let peak = block.iter().fold(0f32, |m, s| m.max(s.abs())).min(1.0);
                        level.store(peak.to_bits(), Ordering::Relaxed);
                        first.lock().unwrap().get_or_insert_with(Instant::now);
                        let _ = tx.send(block);
                    },
                    err_fn,
                    None,
                )
            }};
        }
        let stream = match format {
            cpal::SampleFormat::F32 => input!(f32, |s: f32| s),
            cpal::SampleFormat::I16 => input!(i16, |s: i16| s as f32 / 32768.0),
            cpal::SampleFormat::I32 => input!(i32, |s: i32| s as f32 / 2_147_483_648.0),
            cpal::SampleFormat::U16 => input!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
            other => return Err(format!("Unsupported sound format {other}")),
        }
        .map_err(|e| e.to_string())?;
        drop(tx);
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let writer_path = path.clone();
        let writer_stop = stop.clone();
        let writer_first = first.clone();
        let writer = std::thread::Builder::new()
            .name("audio-writer".into())
            .spawn(move || write_wav(&writer_path, spec, rx, writer_stop, writer_first, loopback))
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Track {
            path,
            loopback,
            volume,
            first,
            level,
            stop,
            stream: Some(stream),
            writer: Some(writer),
        })
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Stop recording and close the file.
    pub fn finish(&mut self) -> Result<(), String> {
        self.stream.take();
        self.stop.store(true, Ordering::Relaxed);
        match self.writer.take().map(|w| w.join()) {
            Some(Ok(r)) => r,
            Some(Err(_)) => Err("The sound writer stopped unexpectedly".into()),
            None => Ok(()),
        }
    }
}

/// The sound sources' levels while nothing is recorded (the recorders' meters), so it is plain
/// before Record that the microphone and the system sound are heard. Nothing is written.
pub struct Monitor {
    key: (bool, Option<String>, Option<String>),
    system: Option<Meter>,
    mic: Option<Meter>,
}

struct Meter {
    _stream: cpal::Stream,
    /// The loudest sample of the last block and when it came.
    level: Arc<std::sync::Mutex<(f32, Instant)>>,
}

impl Meter {
    fn open(loopback: bool, device: Option<&str>) -> Result<Meter, String> {
        let dev = find(loopback, device)?;
        let config = if loopback { dev.default_output_config() } else { dev.default_input_config() }.map_err(|e| e.to_string())?;
        let format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let level = Arc::new(std::sync::Mutex::new((0f32, Instant::now())));
        let err_fn = |e| crate::util::log(&format!("audio meter: {e}"));
        macro_rules! input {
            ($t:ty, $conv:expr) => {{
                let level = level.clone();
                dev.build_input_stream(
                    &stream_config,
                    move |data: &[$t], _: &cpal::InputCallbackInfo| {
                        let peak = data.iter().fold(0f32, |m, s| m.max(($conv(*s) as f32).abs())).min(1.0);
                        if let Ok(mut l) = level.lock() {
                            *l = (peak, Instant::now());
                        }
                    },
                    err_fn,
                    None,
                )
            }};
        }
        let stream = match format {
            cpal::SampleFormat::F32 => input!(f32, |s: f32| s),
            cpal::SampleFormat::I16 => input!(i16, |s: i16| s as f32 / 32768.0),
            cpal::SampleFormat::I32 => input!(i32, |s: i32| s as f32 / 2_147_483_648.0),
            cpal::SampleFormat::U16 => input!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
            other => return Err(format!("Unsupported sound format {other}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Meter { _stream: stream, level })
    }

    fn level(&self) -> f32 {
        // A source that sends nothing (the system sound, when nothing plays) is silent.
        self.level.lock().map(|l| if l.1.elapsed() > Duration::from_millis(300) { 0.0 } else { l.0 }).unwrap_or(0.0)
    }
}

impl Monitor {
    /// Listen to the system sound (when `system`) and the microphone (when one is chosen).
    pub fn open(system: bool, speaker: Option<&str>, mic: Option<&str>) -> Monitor {
        Monitor {
            key: (system, speaker.map(str::to_owned), mic.map(str::to_owned)),
            system: system.then(|| Meter::open(true, speaker).ok()).flatten(),
            mic: mic.and_then(|m| Meter::open(false, Some(m)).ok()),
        }
    }

    /// Listening to these sources already.
    pub fn is_for(&self, system: bool, speaker: Option<&str>, mic: Option<&str>) -> bool {
        self.key.0 == system && self.key.1.as_deref() == speaker && self.key.2.as_deref() == mic
    }

    /// (system, microphone), 0 to 1.
    pub fn levels(&self) -> (f32, f32) {
        (self.system.as_ref().map_or(0.0, Meter::level), self.mic.as_ref().map_or(0.0, Meter::level))
    }
}

/// Write the blocks that come into a WAV file until `stop`; a loopback source's quiet stretches
/// (no blocks at all) become silence, so the file keeps up with the clock.
fn write_wav(
    path: &Path,
    spec: hound::WavSpec,
    rx: mpsc::Receiver<Vec<f32>>,
    stop: Arc<AtomicBool>,
    first: Arc<std::sync::Mutex<Option<Instant>>>,
    loopback: bool,
) -> Result<(), String> {
    let mut wav = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    let frame = spec.channels as u64;
    let mut written: u64 = 0; // samples (all channels)
    let started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(block) => {
                for s in block {
                    wav.write_sample(s).map_err(|e| e.to_string())?;
                }
                written = wav.len() as u64;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if loopback {
            // Silence for the time nothing came, once the device has been quiet a while.
            let since = first.lock().unwrap().unwrap_or(started);
            let due = (since.elapsed().as_secs_f64() * spec.sample_rate as f64) as u64 * frame;
            let behind = due.saturating_sub(written);
            if behind > spec.sample_rate as u64 * frame / 5 {
                let pad = behind - behind % frame;
                for _ in 0..pad {
                    wav.write_sample(0f32).map_err(|e| e.to_string())?;
                }
                written = wav.len() as u64;
                // Note the start, so a source that was silent from the beginning lines up too.
                first.lock().unwrap().get_or_insert(since);
            }
        }
        if stop.load(Ordering::Relaxed) {
            while let Ok(block) = rx.try_recv() {
                for s in block {
                    wav.write_sample(s).map_err(|e| e.to_string())?;
                }
            }
            break;
        }
    }
    wav.finalize().map_err(|e| e.to_string())
}

/// One stretch between a start (or resume) and a pause (or stop).
struct Segment {
    tracks: Vec<Track>,
    started: Instant,
    ended: Option<Instant>,
}

/// A recording: its segments, in a work folder of their own.
pub struct Session {
    pub settings: Settings,
    work: PathBuf,
    segments: Vec<Segment>,
    pub stem: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Recording,
    Paused,
}

impl Session {
    pub fn start(settings: Settings) -> Result<Self, String> {
        if !settings.system_audio && settings.microphone.is_none() {
            return Err("Choose the system sound, a microphone or both".into());
        }
        if !settings.save_wav && !settings.save_mp3 {
            return Err("Choose WAV, MP3 or both".into());
        }
        std::fs::create_dir_all(&settings.output_dir).map_err(|e| e.to_string())?;
        let stem = crate::util::local_stamp("Audio");
        let work = settings.output_dir.join(format!(".{stem}.parts"));
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let mut s = Session {
            settings,
            work,
            segments: Vec::new(),
            stem,
        };
        s.open_segment()?;
        Ok(s)
    }

    fn open_segment(&mut self) -> Result<(), String> {
        let n = self.segments.len();
        let mut tracks = Vec::new();
        if self.settings.system_audio {
            tracks.push(Track::start(
                self.work.join(format!("seg{n:03}_system.wav")),
                true,
                self.settings.speaker.as_deref(),
                self.settings.system_volume,
            )?);
        }
        if let Some(mic) = self.settings.microphone.clone() {
            match Track::start(
                self.work.join(format!("seg{n:03}_mic.wav")),
                false,
                Some(&mic),
                self.settings.mic_volume,
            ) {
                Ok(t) => tracks.push(t),
                Err(e) => {
                    for t in &mut tracks {
                        let _ = t.finish();
                    }
                    return Err(e);
                }
            }
        }
        self.segments.push(Segment {
            tracks,
            started: Instant::now(),
            ended: None,
        });
        Ok(())
    }

    pub fn state(&self) -> State {
        if self.segments.last().is_some_and(|s| s.ended.is_none()) {
            State::Recording
        } else {
            State::Paused
        }
    }

    /// How long has been recorded (pauses left out).
    pub fn elapsed(&self) -> Duration {
        self.segments
            .iter()
            .map(|s| s.ended.unwrap_or_else(Instant::now) - s.started)
            .sum()
    }

    /// The loudest moment of each source now: (system, microphone).
    pub fn levels(&self) -> (f32, f32) {
        let mut out = (0.0, 0.0);
        if let Some(seg) = self.segments.last().filter(|s| s.ended.is_none()) {
            for t in &seg.tracks {
                if t.loopback {
                    out.0 = t.level();
                } else {
                    out.1 = t.level();
                }
            }
        }
        out
    }

    pub fn pause(&mut self) -> Result<(), String> {
        if let Some(seg) = self.segments.last_mut().filter(|s| s.ended.is_none()) {
            seg.ended = Some(Instant::now());
            for t in &mut seg.tracks {
                t.finish()?;
            }
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), String> {
        if self.state() == State::Paused {
            self.open_segment()?;
        }
        Ok(())
    }

    /// Stop, mix and save: the files written.
    pub fn stop(mut self, ffmpeg: &Path) -> Result<Vec<PathBuf>, String> {
        self.pause()?;
        let mut parts = Vec::new();
        for (i, seg) in self.segments.iter().enumerate() {
            let length = seg.ended.unwrap_or_else(Instant::now) - seg.started;
            if length < MIN_SEGMENT {
                continue;
            }
            let first = seg
                .tracks
                .iter()
                .filter_map(|t| *t.first.lock().unwrap())
                .min()
                .unwrap_or(seg.started);
            let mix: Vec<MixTrack> = seg
                .tracks
                .iter()
                .filter(|t| t.path.metadata().is_ok_and(|m| m.len() > 44))
                .map(|t| MixTrack {
                    path: t.path.clone(),
                    offset: t
                        .first
                        .lock()
                        .unwrap()
                        .map(|f| (f - first).as_secs_f64())
                        .unwrap_or(0.0),
                    volume: t.volume,
                })
                .collect();
            if mix.is_empty() {
                continue;
            }
            let out = self.work.join(format!("part{i:03}.wav"));
            run(
                &mix_command(ffmpeg, &mix, &out, Some(length.as_secs_f64())),
                "Mixing the sound",
            )?;
            parts.push(out);
        }
        if parts.is_empty() {
            let _ = std::fs::remove_dir_all(&self.work);
            return Err("Nothing was recorded".into());
        }
        let joined = self.work.join("joined.wav");
        if parts.len() == 1 {
            std::fs::rename(&parts[0], &joined).map_err(|e| e.to_string())?;
        } else {
            let list = self.work.join("parts.txt");
            std::fs::write(&list, concat_list(&parts)).map_err(|e| e.to_string())?;
            run(&join_command(ffmpeg, &list, &joined), "Joining the parts")?;
        }
        let mut saved = Vec::new();
        let dir = self.settings.output_dir.clone();
        if self.settings.save_mp3 {
            let mp3 = unique(&dir.join(format!("{}.mp3", self.stem)));
            run(
                &mp3_command(ffmpeg, &joined, &mp3, self.settings.mp3_bitrate),
                "Making the MP3",
            )?;
            saved.push(mp3);
        }
        if self.settings.save_wav {
            let wav = unique(&dir.join(format!("{}.wav", self.stem)));
            std::fs::rename(&joined, &wav)
                .or_else(|_| std::fs::copy(&joined, &wav).map(|_| ()))
                .map_err(|e| e.to_string())?;
            saved.push(wav);
        }
        let _ = std::fs::remove_dir_all(&self.work);
        Ok(saved)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for seg in &mut self.segments {
            for t in &mut seg.tracks {
                let _ = t.finish();
            }
        }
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

/// One track of a segment's mix.
#[derive(Clone, Debug, PartialEq)]
pub struct MixTrack {
    pub path: PathBuf,
    /// Seconds it started after the segment's first sample.
    pub offset: f64,
    pub volume: f32,
}

fn base(ffmpeg: &Path) -> Vec<String> {
    vec![
        ffmpeg.display().to_string(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
    ]
}

/// Line the tracks up and mix them into one 48 kHz stereo WAV, padded with silence up to the
/// segment's real length and cut there.
pub fn mix_command(ffmpeg: &Path, tracks: &[MixTrack], output: &Path, duration: Option<f64>) -> Vec<String> {
    let mut cmd = base(ffmpeg);
    for t in tracks {
        cmd.push("-i".into());
        cmd.push(t.path.display().to_string());
    }
    let mut graph = Vec::new();
    let mut labels = String::new();
    for (i, t) in tracks.iter().enumerate() {
        let mut steps = Vec::new();
        if t.offset > 0.0005 {
            steps.push(format!("adelay={}:all=1", (t.offset * 1000.0).round() as i64));
        }
        if (t.volume - 1.0).abs() > 0.001 {
            steps.push(format!("volume={:.3}", t.volume));
        }
        steps.push(format!("aresample={RATE}"));
        graph.push(format!("[{i}:a]{}[a{i}]", steps.join(",")));
        labels.push_str(&format!("[a{i}]"));
    }
    let pad = match duration {
        Some(d) if d > 0.0 => format!(",apad=whole_dur={d:.3}"),
        _ => String::new(),
    };
    if tracks.len() > 1 {
        graph.push(format!(
            "{labels}amix=inputs={}:duration=longest:normalize=0,alimiter=limit=0.97{pad}[aout]",
            tracks.len()
        ));
    } else if let Some(last) = graph.last_mut() {
        let cut = last.rfind('[').unwrap_or(last.len());
        *last = format!("{}{pad}[aout]", &last[..cut]);
    }
    cmd.extend(["-filter_complex".into(), graph.join(";"), "-map".into(), "[aout]".into()]);
    cmd.extend([
        "-ac".into(),
        CHANNELS.to_string(),
        "-ar".into(),
        RATE.to_string(),
        "-c:a".into(),
        "pcm_s16le".into(),
    ]);
    if let Some(d) = duration.filter(|d| *d > 0.0) {
        cmd.extend(["-t".into(), format!("{d:.3}")]);
    }
    cmd.push(output.display().to_string());
    cmd
}

pub fn concat_list(parts: &[PathBuf]) -> String {
    parts
        .iter()
        .map(|p| {
            let s = p.display().to_string().replace('\\', "/").replace('\'', "'\\''");
            format!("file '{s}'\n")
        })
        .collect()
}

pub fn join_command(ffmpeg: &Path, list: &Path, output: &Path) -> Vec<String> {
    let mut cmd = base(ffmpeg);
    for a in ["-f", "concat", "-safe", "0", "-i"] {
        cmd.push(a.into());
    }
    cmd.push(list.display().to_string());
    cmd.extend(["-c".into(), "copy".into(), output.display().to_string()]);
    cmd
}

pub fn mp3_command(ffmpeg: &Path, source: &Path, output: &Path, bitrate: u32) -> Vec<String> {
    let mut cmd = base(ffmpeg);
    cmd.extend(["-i".into(), source.display().to_string()]);
    for a in ["-vn", "-c:a", "libmp3lame", "-b:a"] {
        cmd.push(a.into());
    }
    cmd.extend([format!("{bitrate}k"), "-ar".into(), "44100".into(), output.display().to_string()]);
    cmd
}

fn run(cmd: &[String], what: &str) -> Result<(), String> {
    let mut c = std::process::Command::new(&cmd[0]);
    c.args(&cmd[1..]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = c.output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().rev().take(3).collect();
    Err(format!("{what} failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")))
}

#[cfg(test)]
mod tests {
    /// This computer's devices, as the recorder lists them: `cargo test -p mdm-app --lib --
    /// --ignored lists_this_computers_devices --nocapture`.
    /// Three seconds from the default microphone: its loudest moment and the file's size.
    #[test]
    #[ignore = "records this computer's microphone"]
    fn records_this_computers_microphone() {
        let path = std::env::temp_dir().join("mdm-mic-test.wav");
        let mut t = super::Track::start(path.clone(), false, None, 1.0).unwrap();
        let mut loudest = 0f32;
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            loudest = loudest.max(t.level());
        }
        t.finish().unwrap();
        println!("loudest {loudest}, file {} bytes", std::fs::metadata(&path).unwrap().len());
    }

    #[test]
    #[ignore = "prints this computer's devices"]
    fn lists_this_computers_devices() {
        let (outs, ins) = super::devices();
        println!("speakers: {outs:?}\nmicrophones: {ins:?}");
        let host = cpal::default_host();
        use cpal::traits::{DeviceTrait, HostTrait};
        println!("default input: {:?}", host.default_input_device().map(|d| d.name()));
        for d in host.input_devices().unwrap() {
            println!("in {:?} {:?}", d.name(), d.default_input_config());
        }
    }

    use super::*;

    #[test]
    fn two_tracks_are_lined_up_mixed_and_padded() {
        let tracks = [
            MixTrack { path: "s.wav".into(), offset: 0.0, volume: 1.0 },
            MixTrack { path: "m.wav".into(), offset: 0.25, volume: 1.5 },
        ];
        let cmd = mix_command(Path::new("ffmpeg"), &tracks, Path::new("o.wav"), Some(10.0));
        let graph = &cmd[cmd.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert_eq!(
            graph,
            "[0:a]aresample=48000[a0];[1:a]adelay=250:all=1,volume=1.500,aresample=48000[a1];\
             [a0][a1]amix=inputs=2:duration=longest:normalize=0,alimiter=limit=0.97,apad=whole_dur=10.000[aout]"
        );
        assert!(cmd.windows(2).any(|w| w[0] == "-t" && w[1] == "10.000"));
    }

    #[test]
    fn one_track_is_only_padded() {
        let tracks = [MixTrack { path: "s.wav".into(), offset: 0.0, volume: 1.0 }];
        let cmd = mix_command(Path::new("ffmpeg"), &tracks, Path::new("o.wav"), Some(2.0));
        let graph = &cmd[cmd.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert_eq!(graph, "[0:a]aresample=48000,apad=whole_dur=2.000[aout]");
    }

    #[test]
    fn the_join_list_quotes_paths() {
        let text = concat_list(&[PathBuf::from(r"C:\a\it's.wav")]);
        assert_eq!(text, "file 'C:/a/it'\\''s.wav'\n");
    }
}
