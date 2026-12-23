//! The webcam, through Media Foundation: its newest picture whenever it is asked for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Media::MediaFoundation::*;
use windows::core::Interface;

use super::compose::Canvas;
use super::encode::{attribute_text, start_media};

unsafe fn sources() -> windows::core::Result<Vec<(String, IMFActivate)>> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.unwrap();
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut n): (*mut Option<IMFActivate>, u32) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&a, &mut list, &mut n)?;
        let mut out = Vec::new();
        for i in 0..n as usize {
            if let Some(d) = (*list.add(i)).take() {
                let name = d.cast().ok().and_then(|a| attribute_text(&a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME));
                out.push((name.unwrap_or_else(|| format!("Webcam {}", i + 1)), d));
            }
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        Ok(out)
    }
}

pub fn webcams() -> Vec<String> {
    start_media();
    unsafe { sources() }.map(|l| l.into_iter().map(|d| d.0).collect()).unwrap_or_default()
}

#[derive(Default)]
struct Seen {
    newest: Mutex<Option<(u64, Arc<Canvas>)>>,
    problem: Mutex<Option<String>>,
    stop: AtomicBool,
}

pub struct Camera {
    pub name: String,
    seen: Arc<Seen>,
}

impl Camera {
    pub fn open(name: &str) -> Camera {
        let seen = Arc::new(Seen::default());
        let (s, n) = (seen.clone(), name.to_owned());
        let _ = std::thread::Builder::new().name("recorder-webcam".into()).spawn(move || {
            start_media();
            if let Err(e) = unsafe { read(&n, &s) } {
                let said = match e.code().0 as u32 {
                    0x8007_0005 => "Windows doesn't let apps use the camera (Settings, Privacy, Camera)".to_owned(),
                    0xC00D_3704 | 0xC00D_3EA3 | 0xC00D_3EA2 => "The webcam is used by another program or was unplugged".to_owned(),
                    c => format!("The webcam doesn't work: {} ({c:#010x})", e.message().trim()),
                };
                crate::util::log(&format!("recorder: {said}"));
                *s.problem.lock().unwrap() = Some(said);
            }
        });
        Camera { name: name.to_owned(), seen }
    }

    /// The newest picture and its number.
    pub fn picture(&self) -> Option<(u64, Arc<Canvas>)> {
        self.seen.newest.lock().ok()?.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.seen.problem.lock().ok()?.clone()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.seen.stop.store(true, Ordering::Relaxed);
    }
}

unsafe fn read(name: &str, seen: &Seen) -> windows::core::Result<()> {
    unsafe {
        let all = sources()?;
        let none = || windows::core::Error::from(MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED);
        let (_, dev) = all.iter().find(|d| d.0 == name).or(all.first()).ok_or_else(none)?;
        let source: IMFMediaSource = dev.ActivateObject()?;
        let end = |r| {
            let _ = source.Shutdown();
            r
        };
        let go = || -> windows::core::Result<()> {
            let mut a = None;
            MFCreateAttributes(&mut a, 1)?;
            let a = a.unwrap();
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &a)?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            // The best it has up to 1080p that moves well.
            let mut best: Option<(u64, IMFMediaType)> = None;
            let mut i = 0;
            while let Ok(t) = reader.GetNativeMediaType(stream, i) {
                i += 1;
                let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE)?, t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1));
                let (w, h) = (size >> 32, size & 0xffff_ffff);
                let fps = (rate >> 32) / (rate & 0xffff_ffff).max(1);
                if w > 1920 || h > 1080 {
                    continue;
                }
                let worth = if fps >= 24 { 1 << 40 } else { 0 } + w * h * 100 + fps.min(60);
                if best.as_ref().is_none_or(|b| worth > b.0) {
                    best = Some((worth, t));
                }
            }
            if let Some((_, t)) = &best {
                reader.SetCurrentMediaType(stream, None, t)?;
            }
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(stream, None, &want)?;
            let now = reader.GetCurrentMediaType(stream)?;
            let size = now.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
            let stride = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
            let mut n = 0;
            while !seen.stop.load(Ordering::Relaxed) {
                let (mut flags, mut sample) = (0, None);
                reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                    return Err(none());
                }
                let Some(s) = sample else { continue };
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut len))?;
                let line = stride.unsigned_abs() as usize;
                if len as usize >= line * h && line >= w * 4 {
                    let from = std::slice::from_raw_parts(p, len as usize);
                    let mut c = Canvas { w, h, px: Vec::with_capacity(w * h * 4) };
                    for y in 0..h {
                        let y = if stride < 0 { h - 1 - y } else { y };
                        c.px.extend_from_slice(&from[y * line..y * line + w * 4]);
                    }
                    c.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                    n += 1;
                    *seen.newest.lock().unwrap() = Some((n, Arc::new(c)));
                }
                b.Unlock()?;
            }
            Ok(())
        };
        end(go())
    }
}

/// The webcam's picture as it is laid over the screen's: `w` wide, mirrored or not, round or not.
pub fn dress(src: &Canvas, w: usize, mirror: bool, round: bool) -> Canvas {
    let mut cut;
    let mut from = src;
    if round && src.w != src.h {
        // The middle square.
        let side = src.w.min(src.h);
        cut = Canvas { w: side, h: side, px: Vec::with_capacity(side * side * 4) };
        let (x, y) = ((src.w - side) / 2, (src.h - side) / 2);
        for r in y..y + side {
            cut.px.extend_from_slice(&src.px[(r * src.w + x) * 4..(r * src.w + x + side) * 4]);
        }
        from = &cut;
    }
    let w = w.max(2);
    let mut out = Canvas::new(w, (from.h * w / from.w.max(1)).max(2));
    super::compose::scale(from, &mut out);
    if mirror {
        let line = out.w * 4;
        for row in out.px.chunks_exact_mut(line) {
            for x in 0..w / 2 {
                for c in 0..4 {
                    row.swap(x * 4 + c, (w - 1 - x) * 4 + c);
                }
            }
        }
    }
    // Corners: a circle, or slightly rounded.
    let (fw, fh) = (out.w as f32, out.h as f32);
    let r = if round { fw / 2.0 } else { (fw * 0.03).max(4.0) };
    for y in 0..out.h {
        for x in 0..out.w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = ((r - px).max(px - (fw - r)).max(0.0), (r - py).max(py - (fh - r)).max(0.0));
            let cover = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if cover < 1.0 {
                let i = (y * out.w + x) * 4;
                out.px[i..i + 4].iter_mut().for_each(|c| *c = (*c as f32 * cover) as u8);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_webcam_is_mirrored_and_cut_round() {
        let mut c = Canvas::new(160, 90);
        for (i, p) in c.px.chunks_exact_mut(4).enumerate() {
            p[0] = if i % 160 < 80 { 200 } else { 0 };
        }
        let plain = dress(&c, 80, false, false);
        assert_eq!((plain.w, plain.h), (80, 45));
        let at = |c: &Canvas, x: usize, y: usize| c.px[(y * c.w + x) * 4];
        assert_eq!((at(&plain, 10, 20), at(&plain, 70, 20)), (200, 0));
        let turned = dress(&c, 80, true, true);
        assert_eq!((turned.w, turned.h), (80, 80));
        assert_eq!((at(&turned, 10, 40), at(&turned, 70, 40)), (0, 200));
        assert_eq!(turned.px[3], 0, "the corner is clear");
    }
}
