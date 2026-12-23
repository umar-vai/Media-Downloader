//! Screenshots: an area, a screen or a window, into a picture file (and onto the clipboard).

use std::path::{Path, PathBuf};

use super::capture::{Desktop, Pointer, Window};
use super::compose::Canvas;
use super::screen::{self, Region, Settings};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Area(Region),
    Window(isize),
}

/// Take it now. Blocks a moment: off the UI thread.
pub fn take(what: What, pointer: bool) -> Result<Canvas, String> {
    let mut c = Canvas::default();
    let origin = match what {
        What::Area(r) => {
            if r.w < 1 || r.h < 1 {
                return Err("There is nothing to take a picture of".into());
            }
            Desktop::new().grab(r, &mut c);
            (r.x, r.y)
        }
        What::Window(h) => {
            let w = Window::open(h)?;
            let (ww, wh) = w.size().ok_or("The window is closed or minimized")?;
            c.fit(ww as usize, wh as usize);
            w.show(&mut c);
            super::capture::window_rect(h).map_or((0, 0), |r| (r.x, r.y))
        }
    };
    if pointer && let Some((x, y, cursor)) = Pointer::place() {
        Pointer::default().draw(&mut c, x - origin.0, y - origin.1, cursor);
    }
    Ok(c)
}

/// Save it as `st` says, named by the time; the file.
pub fn save(c: &Canvas, st: &Settings) -> Result<PathBuf, String> {
    std::fs::create_dir_all(&st.output_dir).map_err(|e| format!("The folder can't be used: {e}"))?;
    let ext = match st.shot_format.as_str() {
        f @ ("jpg" | "bmp") => f,
        _ => "png",
    };
    let path = unique(&st.output_dir.join(format!("{}.{ext}", crate::util::local_stamp("Screenshot"))));
    write(c, &path, st.shot_quality)?;
    Ok(path)
}

pub fn write(c: &Canvas, path: &Path, quality: u8) -> Result<(), String> {
    let said = |e: &dyn std::fmt::Display| format!("The picture can't be saved: {e}");
    if path.extension().is_some_and(|e| e == "bmp") {
        return std::fs::write(path, bmp(c)).map_err(|e| said(&e));
    }
    let rgb: Vec<u8> = c.px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let img = image::RgbImage::from_raw(c.w as u32, c.h as u32, rgb).ok_or("The picture can't be saved")?;
    if path.extension().is_some_and(|e| e == "jpg") {
        let f = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| said(&e))?);
        return image::codecs::jpeg::JpegEncoder::new_with_quality(f, quality.clamp(10, 100)).encode_image(&img).map_err(|e| said(&e));
    }
    img.save(path).map_err(|e| said(&e))
}

fn bmp(c: &Canvas) -> Vec<u8> {
    let size = 54 + c.px.len();
    let mut b = Vec::with_capacity(size);
    b.extend(b"BM");
    b.extend((size as u32).to_le_bytes());
    b.extend([0; 4]);
    b.extend(54u32.to_le_bytes());
    b.extend(dib_head(c, true));
    b.extend(&c.px);
    b
}

fn dib_head(c: &Canvas, top_down: bool) -> Vec<u8> {
    let h = c.h as i32;
    let mut b = 40u32.to_le_bytes().to_vec();
    b.extend((c.w as i32).to_le_bytes());
    b.extend((if top_down { -h } else { h }).to_le_bytes());
    b.extend([1, 0, 32, 0]);
    b.extend([0; 4]);
    b.extend((c.px.len() as u32).to_le_bytes());
    b.extend([0; 16]);
    b
}

/// Ctrl+V pastes it in a chat, a document...
pub fn copy(c: &Canvas) -> bool {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    // Older programs read a picture from its last row up.
    let mut b = dib_head(c, false);
    c.px.chunks_exact(c.w * 4).rev().for_each(|r| b.extend(r));
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, b.len());
        if mem.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(mem) as *mut u8, b.len());
        GlobalUnlock(mem);
        // Another program may be using it this very moment.
        for _ in 0..10 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                EmptyClipboard();
                let ok = !SetClipboardData(8, mem).is_null(); // CF_DIB
                CloseClipboard();
                return ok;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    }
}

/// `path`, or with a number after the name when there is one already.
pub fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_owned();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    (2..).map(|n| path.with_file_name(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

/// All of the screen the pointer is on.
pub fn here() -> Region {
    let (x, y) = screen::pointer();
    screen::screen_at(&screen::monitors(), x, y).map_or_else(screen::desktop, |m| m.rect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_saved_in_each_format_as_it_was() {
        let mut c = Canvas::new(31, 17);
        c.px.chunks_exact_mut(4).for_each(|p| p[..3].copy_from_slice(&[10, 120, 240]));
        let dir = std::env::temp_dir().join(format!("md-shot-{}", crate::util::random_hex(4)));
        for f in ["png", "jpg", "bmp"] {
            let st = Settings { output_dir: dir.clone(), shot_format: f.into(), ..Default::default() };
            let p = save(&c, &st).unwrap();
            assert_eq!(p.extension().unwrap(), f);
            if f == "bmp" {
                let b = std::fs::read(&p).unwrap();
                assert_eq!((&b[..2], b.len(), &b[54..57]), (&b"BM"[..], 54 + 31 * 17 * 4, &[10, 120, 240][..]));
                continue;
            }
            let i = image::open(&p).unwrap().to_rgb8();
            assert_eq!((i.width(), i.height()), (31, 17));
            let q = i.get_pixel(15, 8).0;
            assert!(q.iter().zip([240, 120, 10]).all(|(a, b): (&u8, i32)| (*a as i32 - b).abs() < 6), "{f}: {q:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
