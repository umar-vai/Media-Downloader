//! The download list: what each download is, where it stands, saved as downloads71.json.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::util::{self, Category};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Status {
    #[default]
    Queued,
    Downloading,
    Paused,
    Complete,
    Failed,
}

/// How a download is fetched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    /// A plain file: the app's own engine, in parts, resumable.
    #[default]
    File,
    /// An HLS playlist (.m3u8): the app's own engine, pieces in parallel, joined by ffmpeg.
    Hls,
    /// A video page (YouTube, Instagram, ...): yt-dlp.
    Video,
    /// A video track and its sound track (Instagram's chats, Facebook): both, joined by ffmpeg.
    Pair,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Item {
    pub id: u64,
    /// A picture of the video from its site (the preview pane, before the file is here).
    pub thumbnail: String,
    /// The sound track of a `Pair` download.
    pub audio_url: String,
    pub url: String,
    /// The page the link was found on.
    pub page_url: String,
    pub referer: String,
    /// Headers the browser sent (User-Agent, Origin...).
    pub headers: Vec<(String, String)>,
    /// The browser's cookies for this download (Netscape file), when it gave them.
    pub cookie_file: String,
    pub name: String,
    pub folder: PathBuf,
    pub kind: Kind,
    /// Video or Audio (a video page).
    pub mode: String,
    pub quality: String,
    pub audio_format: String,
    /// The name was made up from the link: the server's or the video's real name replaces it.
    pub name_guessed: bool,
    /// The user typed this name (a video keeps it instead of its title).
    pub custom_name: bool,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: Status,
    pub error: String,
    pub added: i64,
    pub finished: i64,
    /// Milliseconds spent receiving data (Download complete's "Time taken").
    pub active_ms: u64,
    pub resumable: Option<bool>,
    /// Show "Download complete" for this one.
    pub show_complete: bool,
    /// Its parts as last saved: (start, end, done) of each.
    pub parts: Vec<(u64, u64, u64)>,
    /// A video's other address to try when the first one fails (its page).
    pub fallback_url: String,
    /// Downloads added together (a batch).
    pub batch: String,
}

impl Item {
    pub fn path(&self) -> PathBuf {
        self.folder.join(&self.name)
    }

    pub fn category(&self) -> Category {
        if self.kind != Kind::File && util::ext_of(&self.name).is_empty() {
            return if self.mode == "Audio" { Category::Music } else { Category::Video };
        }
        Category::of(&self.name)
    }

    pub fn fraction(&self) -> Option<f64> {
        match self.size {
            Some(s) if s > 0 => Some((self.downloaded as f64 / s as f64).clamp(0.0, 1.0)),
            _ if self.status == Status::Complete => Some(1.0),
            _ => None,
        }
    }

    pub fn host(&self) -> String {
        let site = if self.page_url.is_empty() { &self.url } else { &self.page_url };
        crate::settings::host_of(site)
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, Status::Downloading | Status::Queued)
    }

    pub fn average_rate(&self) -> Option<f64> {
        (self.active_ms > 500).then(|| self.downloaded as f64 / (self.active_ms as f64 / 1000.0))
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct List {
    pub next_id: u64,
    pub items: Vec<Item>,
}

impl List {
    fn file() -> PathBuf {
        crate::paths::data_dir().join("downloads71.json")
    }

    pub fn load() -> Self {
        let mut list: List = std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        for i in &mut list.items {
            // Whatever ran when the app closed waits for Resume.
            if i.status == Status::Downloading {
                i.status = Status::Paused;
            }
        }
        list.next_id = list.next_id.max(list.items.iter().map(|i| i.id).max().unwrap_or(0) + 1);
        list
    }

    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string(self) {
            let _ = util::write_atomic(&Self::file(), t.as_bytes());
        }
    }

    pub fn add(&mut self, mut item: Item) -> u64 {
        item.id = self.next_id;
        self.next_id += 1;
        item.added = util::now();
        let id = item.id;
        self.items.push(item);
        id
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    pub fn remove(&mut self, id: u64) -> Option<Item> {
        let at = self.items.iter().position(|i| i.id == id)?;
        Some(self.items.remove(at))
    }

    /// A finished download of the same thing (same address, or same page and mode).
    pub fn find_done(&self, url: &str, page_url: &str, mode: &str) -> Option<u64> {
        self.items
            .iter()
            .filter(|i| i.status == Status::Complete && i.path().is_file())
            .find(|i| {
                i.url == url
                    || (!page_url.is_empty() && i.page_url == page_url && i.kind != Kind::File && i.mode == mode)
            })
            .map(|i| i.id)
    }

    /// A path another download in the list will write.
    pub fn takes(&self, path: &std::path::Path) -> bool {
        self.items
            .iter()
            .any(|i| i.status != Status::Complete && i.path() == path)
    }
}
