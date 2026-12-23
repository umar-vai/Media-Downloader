//! The recorders' sound: what the PC plays and the microphone, straight from Windows (WASAPI),
//! both brought to 48 kHz stereo and lined up by the clock Windows stamps each block with.
//!
//! A source that sends nothing (the PC plays nothing) is silence for that long. A device that is
//! unplugged, or a new default one, doesn't end a recording: the source goes on with what there
//! is as soon as there is something.

use std::collections::VecDeque;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::PWSTR;

pub const RATE: i64 = 48_000;

/// Windows' clock for sound and pictures alike, in 100 ns.
pub fn now() -> i64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    static FREQUENCY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    unsafe {
        let f = *FREQUENCY.get_or_init(|| {
            let mut f = 0;
            let _ = QueryPerformanceFrequency(&mut f);
            f.max(1)
        });
        let mut c = 0;
        let _ = QueryPerformanceCounter(&mut c);
        (c as i128 * 10_000_000 / f as i128) as i64
    }
}

/// Stereo samples of one source on the recording's timeline (counted in samples from its start).
#[derive(Default)]
pub struct Lane {
    samples: VecDeque<[f32; 2]>,
    /// Where the first of `samples` is.
    start: i64,
    /// How far the device's clock is from Windows' (smoothed).
    off: f64,
}

/// Further off than this: a real gap, not two clocks drifting apart.
const JUMP: i64 = RATE / 10;

impl Lane {
    /// A block that was heard at `at`.
    pub fn put(&mut self, at: i64, block: &[[f32; 2]]) {
        if self.samples.is_empty() {
            self.start = self.start.max(at);
            self.off = 0.0;
        }
        let off = at - (self.start + self.samples.len() as i64);
        let mut block = block;
        if off > JUMP {
            self.samples.extend(std::iter::repeat_n([0.0; 2], off as usize));
            self.off = 0.0;
        } else if off < -JUMP {
            block = &block[(-off as usize).min(block.len())..];
            self.off = 0.0;
        } else {
            // One sample more or less now and then keeps up with the clock, unheard.
            self.off += (off as f64 - self.off) * 0.05;
            if self.off > 240.0
                && let Some(&last) = self.samples.back()
            {
                self.samples.push_back(last);
            } else if self.off < -240.0 && !block.is_empty() {
                block = &block[1..];
            }
        }
        self.samples.extend(block);
    }

    /// Add the samples from `from` on to `out`; what isn't there is silence. What came before is
    /// forgotten.
    pub fn take(&mut self, from: i64, volume: f32, out: &mut [[f32; 2]]) {
        let past = (from - self.start).clamp(0, self.samples.len() as i64) as usize;
        self.samples.drain(..past);
        self.start += past as i64;
        let lead = (self.start - from).max(0) as usize;
        for (o, s) in out.iter_mut().skip(lead).zip(&self.samples) {
            o[0] += s[0] * volume;
            o[1] += s[1] * volume;
        }
        // Never again before what was taken.
        let end = from + out.len() as i64;
        let used = (end - self.start).clamp(0, self.samples.len() as i64) as usize;
        self.samples.drain(..used);
        self.start = self.start.max(end);
    }
}

/// Bluetooth headsets: Windows stamps what the PC plays with the moment it will reach the ear,
/// more than 100 ms ahead. The picture is on the screen at once, so in a recording such sound came
/// late. This finds how far ahead the stamps are and takes that off.
#[derive(Default)]
struct Ahead(i64);

impl Ahead {
    /// Any speaker's sound is handed over about this long before it is heard (100 ns).
    const USUAL: i64 = 200_000;

    /// When a block of `frames` stamped `at`, and received at `now`, really belongs.
    fn fix(&mut self, at: i64, frames: i64, now: i64) -> i64 {
        let long = frames * 10_000_000 / RATE;
        let ahead = at + long - now - Self::USUAL;
        if ahead > 10_000_000 {
            return now - long; // no sensible stamp
        }
        // The newest block says it best, others have waited a little. Slowly down again, should
        // the device change its delay.
        self.0 = (self.0 - 100).max(ahead).max(0);
        at - self.0
    }
}

/// Two loud sources together stay under the top instead of being cut off there.
pub struct Limiter {
    gain: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter { gain: 1.0 }
    }
}

impl Limiter {
    const TOP: f32 = 0.97;
    pub fn run(&mut self, block: &mut [[f32; 2]]) {
        for s in block {
            let peak = s[0].abs().max(s[1].abs());
            self.gain += (1.0 - self.gain) * 0.0001;
            if peak * self.gain > Self::TOP {
                self.gain = Self::TOP / peak;
            }
            s[0] *= self.gain;
            s[1] *= self.gain;
        }
    }
}

pub fn to_pcm(block: &[[f32; 2]], out: &mut Vec<i16>) {
    out.clear();
    out.extend(block.iter().flatten().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16));
}

// ---- Devices ---------------------------------------------------------------------------------

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    super::encode::start_media();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

unsafe fn owned(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn name_of(d: &IMMDevice) -> Option<String> {
    unsafe {
        let v = d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = v.to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn list(flow: EDataFlow) -> Vec<(String, IMMDevice)> {
    let go = || unsafe {
        let all = enumerator()?.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for i in 0..all.GetCount()? {
            let d = all.Item(i)?;
            if let Some(n) = name_of(&d) {
                out.push((n, d));
            }
        }
        windows::core::Result::Ok(out)
    };
    go().unwrap_or_default()
}

/// The names of the speakers and headsets, and of the microphones. Off the UI thread: a sleeping
/// Bluetooth device can take a while to answer.
pub fn devices() -> (Vec<String>, Vec<String>) {
    let names = |f| list(f).into_iter().map(|d| d.0).collect();
    (names(eRender), names(eCapture))
}

/// The device called `name`, else Windows' default one, and whether it is the default.
fn find(system: bool, name: Option<&str>) -> Result<(IMMDevice, bool), String> {
    let flow = if system { eRender } else { eCapture };
    if let Some(n) = name
        && let Some((_, d)) = list(flow).into_iter().find(|(x, _)| x == n)
    {
        return Ok((d, false));
    }
    unsafe { enumerator().and_then(|e| e.GetDefaultAudioEndpoint(flow, eMultimedia)) }
        .map(|d| (d, true))
        .map_err(|_| if system { "No speaker or headset was found" } else { "No microphone was found" }.to_owned())
}

fn id_of(d: &IMMDevice) -> String {
    unsafe { d.GetId().map(|p| owned(p)).unwrap_or_default() }
}

// ---- Listening -------------------------------------------------------------------------------

#[derive(Default)]
struct Heard {
    lane: Mutex<Lane>,
    /// Whether what is heard is kept for a recording, and when that began ([`now`]).
    keep: AtomicBool,
    zero: AtomicI64,
    /// The loudest sample since it was last asked for (an f32's bits).
    peak: AtomicU32,
    volume: AtomicU32,
    problem: Mutex<Option<String>>,
    stop: AtomicBool,
}

/// One source being listened to, on a thread of its own.
pub struct Source {
    heard: Arc<Heard>,
    level: Mutex<(f32, std::time::Instant)>,
}

impl Source {
    pub fn open(system: bool, device: Option<String>) -> Source {
        let heard = Arc::new(Heard::default());
        heard.volume.store(1f32.to_bits(), Ordering::Relaxed);
        let h = heard.clone();
        let _ = std::thread::Builder::new().name("recorder-sound".into()).spawn(move || listen(system, device, &h));
        Source { heard, level: Mutex::new((0.0, std::time::Instant::now())) }
    }

    /// Keep what is heard from the moment `zero` on.
    fn begin(&self, zero: i64) {
        *self.heard.lane.lock().unwrap() = Lane::default();
        self.heard.zero.store(zero, Ordering::SeqCst);
        self.heard.keep.store(true, Ordering::SeqCst);
    }

    fn end(&self) {
        self.heard.keep.store(false, Ordering::SeqCst);
        *self.heard.lane.lock().unwrap() = Lane::default();
    }

    pub fn set_volume(&self, v: f32) {
        self.heard.volume.store(v.to_bits(), Ordering::Relaxed);
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.heard.volume.load(Ordering::Relaxed))
    }

    pub fn problem(&self) -> Option<String> {
        self.heard.problem.lock().ok()?.clone()
    }

    /// For the meters: up at once, down over a quarter of a second.
    pub fn level(&self) -> f32 {
        let peak = f32::from_bits(self.heard.peak.swap(0, Ordering::Relaxed)) * self.volume();
        let mut l = self.level.lock().unwrap();
        let fallen = (l.0 - l.1.elapsed().as_secs_f32() * 4.0).max(0.0);
        *l = (peak.min(1.0).max(fallen), std::time::Instant::now());
        l.0
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.heard.stop.store(true, Ordering::Relaxed);
    }
}

fn listen(system: bool, device: Option<String>, h: &Heard) {
    super::encode::start_media();
    while !h.stop.load(Ordering::Relaxed) {
        match capture(system, device.as_deref(), h) {
            Ok(()) => {} // another default device: go on with that one
            Err(e) => {
                let mut p = h.problem.lock().unwrap();
                if p.as_ref() != Some(&e) {
                    crate::util::log(&format!("recorder: sound ({}): {e}", if system { "system" } else { "microphone" }));
                }
                *p = Some(e);
                drop(p);
                for _ in 0..10 {
                    if h.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }
}

/// Listen until told to stop, the device goes away (an error), or another becomes the default.
fn capture(system: bool, device: Option<&str>, h: &Heard) -> Result<(), String> {
    let (dev, default) = find(system, device)?;
    let id = id_of(&dev);
    let said = |e: windows::core::Error| match e.code() {
        // Settings → Privacy → Microphone.
        c if c.0 as u32 == 0x8007_0005 => "Windows doesn't let apps use the microphone (Settings, Privacy, Microphone)".to_owned(),
        AUDCLNT_E_DEVICE_INVALIDATED => "The sound device was disconnected".to_owned(),
        _ => format!("The sound device doesn't work: {} ({:#010x})", e.message().trim(), e.code().0),
    };
    unsafe {
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(said)?;
        let format = WAVEFORMATEX {
            wFormatTag: 3, // float
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if system {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &format, None).map_err(said)?;
        let from: IAudioCaptureClient = client.GetService().map_err(said)?;
        client.Start().map_err(said)?;
        *h.problem.lock().unwrap() = None;
        let mut block: Vec<[f32; 2]> = Vec::new();
        let mut looked = std::time::Instant::now();
        let mut ahead = Ahead::default();
        while !h.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(8));
            while from.GetNextPacketSize().map_err(said)? > 0 {
                let (mut data, mut frames, mut flags, mut at) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                from.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut at)).map_err(said)?;
                block.clear();
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    block.resize(frames as usize, [0.0; 2]);
                } else {
                    block.extend_from_slice(std::slice::from_raw_parts(data as *const [f32; 2], frames as usize));
                }
                from.ReleaseBuffer(frames).map_err(said)?;
                let peak = block.iter().flatten().fold(0f32, |m, s| m.max(s.abs()));
                h.peak.fetch_max(peak.to_bits(), Ordering::Relaxed); // (positive floats order as their bits)
                let at = if at == 0 || flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                    now() - frames as i64 * 10_000_000 / RATE
                } else {
                    ahead.fix(at as i64, frames as i64, now())
                };
                if h.keep.load(Ordering::SeqCst) {
                    let index = (at - h.zero.load(Ordering::SeqCst)) * RATE / 10_000_000;
                    // What was heard before the start isn't part of it.
                    let early = (-index).clamp(0, frames as i64) as usize;
                    if early < block.len() {
                        h.lane.lock().unwrap().put(index + early as i64, &block[early..]);
                    }
                }
            }
            if default && looked.elapsed() > Duration::from_secs(1) {
                looked = std::time::Instant::now();
                if find(system, device).is_ok_and(|(d, _)| id_of(&d) != id) {
                    let _ = client.Stop();
                    return Ok(());
                }
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

/// The chosen sources: listened to for the meters, and by a recording while it runs.
pub struct Sources {
    key: (bool, Option<String>, Option<String>),
    pub system: Option<Source>,
    pub mic: Option<Source>,
}

impl Sources {
    /// A name of "" is Windows' default one.
    pub fn open(system: bool, speaker: Option<&str>, mic: Option<&str>) -> Sources {
        Sources {
            key: (system, speaker.map(str::to_owned), mic.map(str::to_owned)),
            system: system.then(|| Source::open(true, speaker.map(str::to_owned))),
            mic: mic.map(|m| Source::open(false, Some(m.to_owned()).filter(|m| !m.is_empty()))),
        }
    }

    pub fn is_for(&self, system: bool, speaker: Option<&str>, mic: Option<&str>) -> bool {
        self.key.0 == system && self.key.1.as_deref() == speaker && self.key.2.as_deref() == mic
    }

    pub fn all(&self) -> impl Iterator<Item = &Source> {
        self.system.iter().chain(&self.mic)
    }

    pub fn levels(&self) -> (f32, f32) {
        (self.system.as_ref().map_or(0.0, Source::level), self.mic.as_ref().map_or(0.0, Source::level))
    }

    pub fn problem(&self) -> Option<String> {
        self.all().find_map(Source::problem)
    }

    pub fn begin(&self, zero: i64) {
        self.all().for_each(|s| s.begin(zero));
    }

    pub fn end(&self) {
        self.all().for_each(Source::end);
    }

    /// The samples from `from` on: the mix, and each source alone when `alone` is there for it
    /// (system, microphone).
    pub fn take(&self, from: i64, mix: &mut [[f32; 2]], alone: &mut [Vec<[f32; 2]>; 2]) {
        mix.fill([0.0; 2]);
        for (s, one) in [&self.system, &self.mic].into_iter().zip(alone) {
            one.clear();
            let Some(s) = s else { continue };
            one.resize(mix.len(), [0.0; 2]);
            s.heard.lane.lock().unwrap().take(from, s.volume(), one);
            for (m, o) in mix.iter_mut().zip(one.iter()) {
                m[0] += o[0];
                m[1] += o[1];
            }
        }
    }
}

// ---- WAV -------------------------------------------------------------------------------------

/// A 16-bit stereo WAV written as the sound comes; its header is right every second or so, so
/// a crash loses no more than that. A WAV can't pass 4 GB (six hours): another file goes on.
pub struct Wav {
    first: PathBuf,
    parts: Vec<PathBuf>,
    out: std::io::BufWriter<std::fs::File>,
    bytes: u64,
    told: u64,
    most: u64,
}

impl Wav {
    pub fn create(path: &Path) -> std::io::Result<Wav> {
        Self::with_most(path, 0xFFFF_0000)
    }

    fn with_most(path: &Path, most: u64) -> std::io::Result<Wav> {
        let out = Self::begin(path)?;
        Ok(Wav { first: path.to_owned(), parts: vec![path.to_owned()], out, bytes: 0, told: 0, most })
    }

    fn begin(path: &Path) -> std::io::Result<std::io::BufWriter<std::fs::File>> {
        let mut out = std::io::BufWriter::with_capacity(1 << 16, std::fs::File::create(path)?);
        let mut h = Vec::with_capacity(44);
        h.extend(b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0");
        h.extend((RATE as u32).to_le_bytes());
        h.extend((RATE as u32 * 4).to_le_bytes());
        h.extend(b"\x04\0\x10\0data\0\0\0\0");
        out.write_all(&h)?;
        Ok(out)
    }

    fn sizes(&mut self) -> std::io::Result<()> {
        self.out.seek(SeekFrom::Start(4))?;
        self.out.write_all(&(self.bytes as u32 + 36).to_le_bytes())?;
        self.out.seek(SeekFrom::Start(40))?;
        self.out.write_all(&(self.bytes as u32).to_le_bytes())?;
        self.out.seek(SeekFrom::End(0))?;
        self.told = self.bytes;
        Ok(())
    }

    pub fn write(&mut self, pcm: &[i16]) -> std::io::Result<()> {
        if self.bytes + pcm.len() as u64 * 2 > self.most {
            self.sizes()?;
            self.out.flush()?;
            let stem = self.first.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let next = self.first.with_file_name(format!("{stem} (part {}).wav", self.parts.len() + 1));
            self.out = Self::begin(&next)?;
            self.parts.push(next);
            (self.bytes, self.told) = (0, 0);
        }
        for v in pcm {
            self.out.write_all(&v.to_le_bytes())?;
        }
        self.bytes += pcm.len() as u64 * 2;
        if self.bytes - self.told > RATE as u64 * 4 {
            self.sizes()?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> std::io::Result<Vec<PathBuf>> {
        self.sizes()?;
        self.out.flush()?;
        Ok(self.parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(v: f32, n: usize) -> Vec<[f32; 2]> {
        vec![[v, -v]; n]
    }
    fn taken(l: &mut Lane, from: i64, n: usize) -> Vec<f32> {
        let mut out = vec![[0.0; 2]; n];
        l.take(from, 1.0, &mut out);
        out.iter().map(|s| s[0]).collect()
    }

    #[test]
    fn a_quiet_stretch_is_silence_and_what_follows_is_at_its_time() {
        let mut l = Lane::default();
        l.put(10, &block(0.5, 10));
        // Nothing was played for a second.
        l.put(48_020, &block(0.25, 10));
        let got = taken(&mut l, 0, 48_040);
        assert_eq!((got[9], got[10], got[19], got[20]), (0.0, 0.5, 0.5, 0.0));
        assert_eq!((got[48_019], got[48_020], got[48_029], got[48_030]), (0.0, 0.25, 0.25, 0.0));
    }

    #[test]
    fn a_block_that_comes_after_its_time_was_written_is_not_put_later() {
        let mut l = Lane::default();
        assert_eq!(taken(&mut l, 0, 1000), vec![0.0; 1000]);
        l.put(500, &block(0.5, 1000));
        // Half of it is past; Lane keeps to where the writer is.
        let got = taken(&mut l, 1000, 500);
        assert!(got.iter().all(|s| *s == 0.5));
    }

    #[test]
    fn a_device_whose_clock_runs_fast_or_slow_stays_in_step() {
        for (real, claimed) in [(480, 479.5), (480, 480.5)] {
            let mut l = Lane::default();
            let mut worst = 0i64;
            for i in 0..60_000i64 {
                let at = (i as f64 * claimed) as i64;
                l.put(at, &block(0.5, real));
                worst = worst.max((at + real as i64 - (l.start + l.samples.len() as i64)).abs());
                let mut out = vec![[0.0; 2]; 480];
                l.take(at - 9600, 1.0, &mut out);
            }
            // Ten minutes with a clock a thousandth off would be 0.6 s apart; it stays within 15 ms.
            assert!(worst < 720, "{worst} samples off");
        }
    }

    #[test]
    fn stamps_ahead_of_time_are_brought_back_and_others_left_alone() {
        const MS: i64 = 10_000;
        // An ordinary speaker or a microphone: as stamped.
        let mut a = Ahead::default();
        for i in 0..100 {
            let at = i * 10 * MS;
            assert_eq!(a.fix(at, 480, at + 12 * MS), at);
        }
        // Bluetooth, 165 ms ahead, looked at every 8 ms or so: within a few ms of its time.
        let mut a = Ahead::default();
        for i in 0..1000i64 {
            let real = i * 10 * MS;
            let waited = i % 7 * MS;
            let got = a.fix(real + 165 * MS, 480, real + 10 * MS + waited);
            if i > 7 {
                assert!((got - real - 20 * MS).abs() < 2 * MS, "{i}: {}", (got - real) / MS);
            }
        }
        // A stamp from nowhere counts as now and spoils nothing.
        assert_eq!(a.fix(i64::MAX / 4, 480, 50 * MS), 40 * MS);
        assert!(a.0 < 170 * MS);
    }

    #[test]
    fn two_loud_sources_are_held_under_the_top() {
        let mut b = block(1.8, 4800);
        Limiter::default().run(&mut b);
        assert!(b.iter().flatten().all(|s| s.abs() <= 0.9701));
        let mut quiet = block(0.5, 100);
        Limiter::default().run(&mut quiet);
        assert!(quiet.iter().all(|s| (s[0] - 0.5).abs() < 1e-6));
    }

    #[test]
    fn a_wav_is_whole_while_it_is_written_and_goes_on_in_another_file_when_full() {
        let dir = std::env::temp_dir().join(format!("md-wav-{}", crate::util::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Wav::with_most(&dir.join("a.wav"), 400).unwrap();
        for _ in 0..3 {
            w.write(&[7i16; 100]).unwrap();
        }
        let parts = w.finish().unwrap();
        assert_eq!(parts, [dir.join("a.wav"), dir.join("a (part 2).wav")]);
        let b = std::fs::read(&parts[0]).unwrap();
        assert_eq!((b.len(), &b[4..8], &b[40..44]), (444, &436u32.to_le_bytes()[..], &400u32.to_le_bytes()[..]));
        assert_eq!(std::fs::read(&parts[1]).unwrap().len(), 244);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Only counts what the microphone sends; nothing is kept.
    #[test]
    #[ignore = "opens this computer's microphone"]
    fn the_microphone_is_heard() {
        super::super::encode::start_media();
        println!("microphones: {:?}", devices().1);
        let src = Source::open(false, None);
        src.begin(now());
        for second in 0..7 {
            std::thread::sleep(Duration::from_secs(1));
            let sent = src.heard.lane.lock().unwrap().samples.len();
            println!("microphone: {sent} samples after {} s, loudest {}, problem {:?}", second + 1, src.level(), src.problem());
        }
    }

    /// When a quiet beep was handed to Windows, when Windows says it is played, and when the
    /// loopback says it was heard.
    #[test]
    #[ignore = "plays a quiet beep on this computer"]
    fn when_the_system_sound_is_heard() {
        super::super::encode::start_media();
        let src = Source::open(true, None);
        std::thread::sleep(Duration::from_millis(500));
        let zero = now();
        src.begin(zero);
        unsafe {
            let (dev, _) = find(true, None).unwrap();
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
            let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 384000, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &f, None).unwrap();
            let out: IAudioRenderClient = client.GetService().unwrap();
            let clock: IAudioClock = client.GetService().unwrap();
            let size = client.GetBufferSize().unwrap() as i64;
            println!("latency said: {} ms, buffer {size}", client.GetStreamLatency().unwrap() / 10_000);
            let rate = clock.GetFrequency().unwrap() as f64;
            let mut n = 0i64;
            let mut given = Vec::new();
            let mut played = Vec::new();
            client.Start().unwrap();
            let start = now();
            while now() - start < 45_000_000 {
                let free = size.min(960) - client.GetCurrentPadding().unwrap() as i64;
                if free > 0 {
                    let p = std::slice::from_raw_parts_mut(out.GetBuffer(free as u32).unwrap() as *mut [f32; 2], free as usize);
                    for (i, s) in p.iter_mut().enumerate() {
                        let at = n + i as i64;
                        if at % 48000 == 24000 {
                            given.push((at, now()));
                        }
                        let on = (at + 24000) % 48000 < 2400;
                        *s = [if on { 0.05 * (at as f32 * 12000.0 / 48000.0 * std::f32::consts::TAU).sin() + 0.05 * (at as f32 * 12000.0 / 48000.0 * std::f32::consts::TAU).cos() } else { 0.0 }; 2];
                    }
                    out.ReleaseBuffer(free as u32, 0).unwrap();
                    n += free;
                }
                let (mut pos, mut q) = (0u64, 0u64);
                clock.GetPosition(&mut pos, Some(&mut q)).unwrap();
                played.push((pos as f64 / rate * 48000.0, q as i64));
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut all = vec![[0f32; 2]; 48000 * 4];
            src.heard.lane.lock().unwrap().take(0, 1.0, &mut all);
            // The beep's own pitch, 12 kHz, in 10 ms.
            let loud = |i: usize| {
                let (mut a, mut b) = (0f32, 0f32);
                for (k, s) in all[i..i + 480].iter().enumerate() {
                    let t = k as f32 / 4.0 * std::f32::consts::TAU;
                    a += s[0] * t.sin();
                    b += s[0] * t.cos();
                }
                (a * a + b * b).sqrt() / 240.0
            };
            let mut heard = Vec::new();
            let mut on = false;
            for i in (0..all.len() - 480).step_by(48) {
                let l = loud(i);
                if l > 0.03 && !on {
                    heard.push(i as i64 * 10_000_000 / 48000 + zero);
                }
                on = l > 0.03 || on && l > 0.01;
            }
            for (at, t) in given {
                let play = played.iter().filter(|p| p.0 > 0.0).map(|p| p.1 + ((at as f64 - p.0) / 48000.0 * 1e7) as i64).last().unwrap_or(0);
                let near = heard.iter().min_by_key(|h| (**h - t).abs()).copied().unwrap_or(0);
                if (near - t).abs() > 5_000_000 {
                    continue; // the last one, after the end
                }
                println!("played {:+} ms, heard {:+} ms after it was given", (play - t) / 10_000, (near - t) / 10_000);
            }
        }
    }
}
