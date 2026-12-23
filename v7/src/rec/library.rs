//! The recordings and screenshots there are, newest first: read off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Image,
    Sound,
}

impl Kind {
    pub fn of(p: &Path) -> Option<Kind> {
        Some(match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "avi" | "mov" => Kind::Video,
            "png" | "jpg" | "jpeg" | "bmp" => Kind::Image,
            "mp3" | "wav" | "m4a" => Kind::Sound,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub kind: Kind,
    pub bytes: u64,
    pub at: SystemTime,
}

pub fn read(dir: &Path) -> Vec<Item> {
    let mut v: Vec<Item> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let kind = Kind::of(&path)?;
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some(Item { path, kind, bytes: m.len(), at: m.modified().ok()? })
        })
        .collect();
    v.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.path.cmp(&a.path)));
    v
}

/// What is known of one file.
#[derive(Clone, Default)]
pub struct About {
    pub path: PathBuf,
    /// "1920 × 1080   00:03:21"
    pub text: String,
    /// Width, height, RGBA.
    pub picture: Option<(usize, usize, Vec<u8>)>,
}

#[derive(Default)]
struct State {
    items: Vec<Item>,
    reading: bool,
    about: Option<Arc<About>>,
}

#[derive(Clone, Default)]
pub struct Library(Arc<Mutex<State>>);

impl Library {
    /// Read the folder again; `wake` when that is done.
    pub fn refresh(&self, dir: PathBuf, wake: impl Fn() + Send + 'static) {
        if std::mem::replace(&mut self.0.lock().unwrap().reading, true) {
            return;
        }
        let me = self.0.clone();
        std::thread::spawn(move || {
            let items = read(&dir);
            let mut s = me.lock().unwrap();
            (s.items, s.reading) = (items, false);
            drop(s);
            wake();
        });
    }

    pub fn of(&self, kind: Kind) -> Vec<Item> {
        self.0.lock().unwrap().items.iter().filter(|i| i.kind == kind).cloned().collect()
    }

    pub fn forget(&self, p: &Path) {
        self.0.lock().unwrap().items.retain(|i| i.path != p);
    }

    /// More of the file chosen in the list, once it has been read.
    pub fn about(&self, item: &Item, wake: impl Fn() + Send + 'static) -> Option<Arc<About>> {
        let mut s = self.0.lock().unwrap();
        if let Some(a) = s.about.as_ref().filter(|a| a.path == item.path) {
            return Some(a.clone());
        }
        s.about = Some(Arc::new(About { path: item.path.clone(), ..Default::default() }));
        let (me, item) = (self.0.clone(), item.clone());
        std::thread::spawn(move || {
            let long = |t: f64| super::frame::clock(std::time::Duration::from_secs_f64(t.max(0.0)));
            let text = match item.kind {
                Kind::Image => image::image_dimensions(&item.path).map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(),
                _ => match super::mp4::about(&item.path) {
                    Some((0, _, t)) => long(t),
                    Some((w, h, t)) => format!("{w} × {h}   {}", long(t)),
                    None => String::new(),
                },
            };
            let picture = crate::win::thumbnail(&item.path, 256).filter(|p| !p.3).map(|p| (p.0 as usize, p.1 as usize, p.2));
            let mut s = me.lock().unwrap();
            if s.about.as_ref().is_some_and(|a| a.path == item.path) {
                s.about = Some(Arc::new(About { path: item.path, text, picture }));
            }
            drop(s);
            wake();
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_is_first_and_other_files_are_left_out() {
        let d = std::env::temp_dir().join(format!("md-lib-{}", crate::util::random_hex(4)));
        std::fs::create_dir_all(d.join("folder.mp4")).unwrap();
        for (n, t) in [("a.mp4", 10), ("রেকর্ড.MP4", 30), ("b.png", 20), ("c.txt", 40), ("d.wav", 5)] {
            let f = std::fs::File::create(d.join(n)).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + t)).unwrap();
        }
        let names: Vec<_> = read(&d).iter().map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["রেকর্ড.MP4", "b.png", "a.mp4", "d.wav"]);
        assert!(read(&d.join("not there")).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }
}
