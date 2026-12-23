//! Pictures and sound into an MP4 (or sound into an MP3) with Windows' own Media Foundation: the
//! graphics card's H.264/H.265 encoder when it has one, Windows' software one otherwise. No
//! ffmpeg. The MP4 is written in fragments (see [`super::mp4`]).

use std::path::Path;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, HSTRING, Interface};

pub const RATE: u32 = 48_000;

/// COM and Media Foundation on this thread (they stay up while the app runs).
pub fn start_media() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        ONCE.call_once(|| {
            if let Err(e) = MFStartup(MF_VERSION, 0) {
                crate::util::log(&format!("recorder: Media Foundation: {e}"));
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Video {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub hevc: bool,
    /// The graphics card's encoder.
    pub hardware: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// kbit/s: 96, 128, 160 or 192.
    Aac(u32),
    Mp3(u32),
}

pub struct Encoder {
    writer: IMFSinkWriter,
    video: Option<u32>,
    sound: Option<u32>,
    size: (u32, u32),
}

// The sink writer takes samples from any thread (both of the recorder's are in the MTA).
unsafe impl Send for Encoder {}
unsafe impl Sync for Encoder {}

/// A picture ready to be written, any number of times.
#[derive(Clone)]
pub struct Picture(IMFMediaBuffer);
unsafe impl Send for Picture {}

fn why(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{what}: {} ({:#010x})", e.message().trim(), e.code().0)
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

/// Whether players take the picture's colours by the newer rule (HD) or the older one, from its
/// size alone; the picture is made (and labelled) to fit.
pub fn is_hd(w: u32, h: u32) -> bool {
    w >= 1280 || h > 576
}

unsafe fn video_type(v: &Video, sub: &GUID) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(v.w, v.h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(v.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        let hd = is_hd(v.w, v.h);
        t.SetUINT32(&MF_MT_YUV_MATRIX, if hd { MFVideoTransferMatrix_BT709.0 } else { MFVideoTransferMatrix_BT601.0 } as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, if hd { MFVideoPrimaries_BT709.0 } else { MFVideoPrimaries_SMPTE170M.0 } as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

unsafe fn sound_type(sub: &GUID, bytes_per_second: u32, bits: u32) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
        if bits > 0 {
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits)?;
        }
        Ok(t)
    }
}

impl Encoder {
    pub fn create(path: &Path, video: Option<Video>, sound: Option<Sound>) -> Result<Encoder, String> {
        start_media();
        unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 4).map_err(why("Media Foundation"))?;
            let a = a.ok_or("Media Foundation gave nothing")?;
            let mp3 = matches!(sound, Some(Sound::Mp3(_)));
            // In fragments, what was written can be played whatever happens then. Windows doesn't
            // take H.265 in them: that is an ordinary MP4, whole only once it is finished.
            let kind = match video {
                _ if mp3 => &MFTranscodeContainerType_MP3,
                Some(v) if v.hevc => &MFTranscodeContainerType_MPEG4,
                _ => &MFTranscodeContainerType_FMPEG4,
            };
            let set = || -> windows::core::Result<()> {
                a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, kind)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, video.is_some_and(|v| v.hardware) as u32)?;
                // The recorder keeps the time itself; it must never be made to wait here.
                a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)
            };
            set().map_err(why("Media Foundation"))?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &a).map_err(why("The file can't be made"))?;
            let mut out = Encoder { writer, video: None, sound: None, size: (0, 0) };
            if let Some(v) = video {
                out.size = (v.w, v.h);
                out.video = Some(out.add_video(&v).map_err(why("The video encoder"))?);
            }
            if let Some(s) = sound {
                out.sound = Some(out.add_sound(s).map_err(why("The sound encoder"))?);
            }
            out.writer.BeginWriting().map_err(why("The encoder can't start"))?;
            Ok(out)
        }
    }

    unsafe fn add_video(&self, v: &Video) -> windows::core::Result<u32> {
        unsafe {
            let t = video_type(v, if v.hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
            t.SetUINT32(&MF_MT_AVG_BITRATE, v.bitrate)?;
            t.SetUINT32(&MF_MT_MPEG2_PROFILE, if v.hevc { eAVEncH265VProfile_Main_420_8.0 } else { eAVEncH264VProfile_High.0 } as u32)?;
            let stream = self.writer.AddStream(&t)?;
            let input = video_type(v, &MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, v.w)?;
            input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            // Bits go where something moves (a still screen takes nearly none), and a whole
            // picture every two seconds, for quick seeking and cutting.
            let mut want = None;
            MFCreateAttributes(&mut want, 4)?;
            let want = want.unwrap();
            want.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32)?;
            want.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, v.bitrate)?;
            want.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, v.bitrate.saturating_mul(2))?;
            want.SetUINT32(&CODECAPI_AVEncMPVGOPSize, v.fps * 2)?;
            if self.writer.SetInputMediaType(stream, &input, &want).is_err() {
                // An encoder that doesn't know one of these: as it likes.
                self.writer.SetInputMediaType(stream, &input, None)?;
            }
            Ok(stream)
        }
    }

    unsafe fn add_sound(&self, s: Sound) -> windows::core::Result<u32> {
        unsafe {
            let t = match s {
                Sound::Aac(kbps) => {
                    let t = sound_type(&MFAudioFormat_AAC, kbps.clamp(96, 192) * 125, 16)?;
                    t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
                    t
                }
                Sound::Mp3(kbps) => {
                    // Windows' MP3 encoder says itself what it can write; the type has a tail
                    // that can't be guessed.
                    let list = MFTranscodeGetAudioOutputAvailableTypes(&MFAudioFormat_MP3, MFT_ENUM_FLAG_ALL.0 as u32, None)?;
                    let mut best: Option<(u32, IMFMediaType)> = None;
                    for i in 0..list.GetElementCount()? {
                        let t: IMFMediaType = list.GetElement(i)?.cast()?;
                        if t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != RATE || t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != 2 {
                            continue;
                        }
                        let off = t.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND)?.abs_diff(kbps * 125);
                        if best.as_ref().is_none_or(|b| off < b.0) {
                            best = Some((off, t));
                        }
                    }
                    best.ok_or_else(|| windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?.1
                }
            };
            let stream = self.writer.AddStream(&t)?;
            let input = sound_type(&MFAudioFormat_PCM, RATE * 4, 16)?;
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            self.writer.SetInputMediaType(stream, &input, None)?;
            Ok(stream)
        }
    }

    /// A picture in NV12, filled in by `fill`.
    pub fn picture(&self, fill: impl FnOnce(&mut [u8])) -> Result<Picture, String> {
        let (w, h) = self.size;
        buffer((w * h * 3 / 2) as usize, fill).map(Picture).map_err(why("Out of memory"))
    }

    /// `time` and `length` in 100 ns.
    pub fn write_picture(&self, p: &Picture, time: i64, length: i64) -> Result<(), String> {
        match self.video {
            Some(s) => self.write(s, &p.0, time, length).map_err(why("Writing the video")),
            None => Ok(()),
        }
    }

    /// Stereo samples at 48 kHz.
    pub fn write_sound(&self, pcm: &[i16], time: i64) -> Result<(), String> {
        let Some(s) = self.sound.filter(|_| !pcm.is_empty()) else { return Ok(()) };
        let go = || {
            let b = buffer(pcm.len() * 2, |to| {
                for (to, v) in to.chunks_exact_mut(2).zip(pcm) {
                    to.copy_from_slice(&v.to_le_bytes());
                }
            })?;
            self.write(s, &b, time, pcm.len() as i64 / 2 * 10_000_000 / RATE as i64)
        };
        go().map_err(why("Writing the sound"))
    }

    fn write(&self, stream: u32, b: &IMFMediaBuffer, time: i64, length: i64) -> windows::core::Result<()> {
        unsafe {
            let s = MFCreateSample()?;
            s.AddBuffer(b)?;
            s.SetSampleTime(time)?;
            s.SetSampleDuration(length)?;
            self.writer.WriteSample(stream, &s)
        }
    }

    /// Pictures given but not yet encoded.
    pub fn waiting(&self) -> u64 {
        let Some(s) = self.video else { return 0 };
        let mut st = MF_SINK_WRITER_STATISTICS { cb: std::mem::size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
        match unsafe { self.writer.GetStatistics(s, &mut st) } {
            Ok(()) => st.qwNumSamplesReceived.saturating_sub(st.qwNumSamplesEncoded),
            Err(_) => 0,
        }
    }

    pub fn finish(self) -> Result<(), String> {
        unsafe { self.writer.Finalize() }.map_err(why("Finishing the file"))
    }
}

fn buffer(size: usize, fill: impl FnOnce(&mut [u8])) -> windows::core::Result<IMFMediaBuffer> {
    unsafe {
        let b = MFCreateMemoryBuffer(size as u32)?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        fill(std::slice::from_raw_parts_mut(p, size));
        b.Unlock()?;
        b.SetCurrentLength(size as u32)?;
        Ok(b)
    }
}

/// The graphics card's encoders: (H.264, H.265), by name.
pub fn hardware_encoders() -> (Option<String>, Option<String>) {
    start_media();
    let find = |sub: GUID| unsafe {
        let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: sub };
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&out), &mut list, &mut n).ok()?;
        let mut name = None;
        for i in 0..n as usize {
            if let Some(a) = (*list.add(i)).take()
                && name.is_none()
            {
                name = attribute_text(&a.cast::<IMFAttributes>().ok()?, &MFT_FRIENDLY_NAME_Attribute);
            }
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        name
    };
    (find(MFVideoFormat_H264), find(MFVideoFormat_HEVC))
}

pub unsafe fn attribute_text(a: &IMFAttributes, key: &GUID) -> Option<String> {
    unsafe {
        let mut p = windows::core::PWSTR::null();
        let mut n = 0;
        a.GetAllocatedString(key, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// Bits a second for a picture this large: `quality` 10 to 100.
pub fn bitrate(w: u32, h: u32, fps: u32, quality: u32, hevc: bool) -> u32 {
    let q = quality.clamp(10, 100) as f64 / 100.0;
    // Twice the frames need far less than twice the bits: they are more alike.
    let frames = 30.0 * (fps.max(1) as f64 / 30.0).powf(0.6);
    let per_pixel = 0.02 + 0.2 * q * q;
    let bits = w as f64 * h as f64 * frames * per_pixel * if hevc { 0.65 } else { 1.0 };
    bits.clamp(400_000.0, 120_000_000.0) as u32
}
