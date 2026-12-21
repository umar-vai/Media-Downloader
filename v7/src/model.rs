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

/// What tells whether two downloads are of the same thing.
pub struct Same<'a> {
    pub url: &'a str,
    pub page_url: &'a str,
    pub kind: &'a Kind,
    pub mode: &'a str,
    pub name: &'a str,
}

impl Same<'_> {
    /// The page a video is on: its own link when that is a page (a link pasted into Add URL).
    fn page(&self) -> &str {
        let page = if self.page_url.is_empty() && *self.kind == Kind::Video { self.url } else { self.page_url };
        page.split('#').next().unwrap_or("")
    }

    pub fn is(&self, other: &Same) -> bool {
        if self.url == other.url {
            return true;
        }
        let page = self.page();
        if page.is_empty() || page != other.page() {
            return false;
        }
        // A stream's address changes each time the page is opened: the page tells.
        let paged = |k: &Kind| matches!(k, Kind::Hls | Kind::Video);
        if paged(self.kind) && paged(other.kind) {
            return self.mode == other.mode;
        }
        // Many files (or a chat's many videos) can be on one page: the same address but for its
        // signature, and for a file the same name too ("get.php?id=1" and "?id=2" are two files).
        let bare = |u: &str| u.split(['?', '#']).next().unwrap_or("").to_string();
        self.kind == other.kind
            && bare(self.url) == bare(other.url)
            && (*self.kind == Kind::Pair || self.name.to_lowercase() == other.name.to_lowercase())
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

    /// A download of the same thing that isn't finished: running, waiting, stopped, or (when
    /// `retrying` says so) failed and about to start again by itself. One that failed for good
    /// is left out: sending it again from the browser is how it gets a fresh link.
    pub fn find_unfinished(&self, new: &Same, retrying: impl Fn(u64) -> bool) -> Option<u64> {
        self.items
            .iter()
            .filter(|i| match i.status {
                Status::Complete => false,
                Status::Failed => retrying(i.id),
                _ => true,
            })
            .find(|i| Same { url: &i.url, page_url: &i.page_url, kind: &i.kind, mode: &i.mode, name: &i.name }.is(new))
            .map(|i| i.id)
    }

    /// A path another download in the list will write.
    pub fn takes(&self, path: &std::path::Path) -> bool {
        self.items
            .iter()
            .any(|i| i.status != Status::Complete && i.path() == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(url: &str, page: &str, kind: Kind, status: Status) -> Item {
        Item { url: url.into(), page_url: page.into(), kind, status, mode: "Video".into(), name: "a.mp4".into(), ..Default::default() }
    }

    fn found(item: Item, url: &str, page: &str, kind: Kind, mode: &str, name: &str, retrying: bool) -> bool {
        let mut l = List { next_id: 1, items: vec![] };
        l.add(item);
        l.find_unfinished(&Same { url, page_url: page, kind: &kind, mode, name }, |_| retrying).is_some()
    }

    #[test]
    fn the_same_link_is_found_until_it_is_finished() {
        for (status, retrying, want) in [
            (Status::Downloading, false, true),
            (Status::Queued, false, true),
            (Status::Paused, false, true),
            (Status::Failed, true, true),
            (Status::Failed, false, false),
            (Status::Complete, false, false),
        ] {
            let i = item("https://x/a.zip", "", Kind::File, status);
            assert_eq!(found(i, "https://x/a.zip", "", Kind::File, "Video", "a.zip", retrying), want, "{status:?}");
        }
    }

    #[test]
    fn a_stream_with_a_new_signature_is_the_same_video() {
        let i = || item("https://cdn/m.m3u8?t=1", "https://site/ep-1#x", Kind::Hls, Status::Downloading);
        assert!(found(i(), "https://cdn/m.m3u8?t=2", "https://site/ep-1", Kind::Hls, "Video", "b", false));
        // The page itself, sent from the browser or pasted into Add URL.
        assert!(found(i(), "https://site/ep-1", "", Kind::Video, "Video", "b", false));
        // Its sound alone is another file, and another episode another video.
        assert!(!found(i(), "https://cdn/m.m3u8?t=2", "https://site/ep-1", Kind::Hls, "Audio", "b", false));
        assert!(!found(i(), "https://cdn/n.m3u8", "https://site/ep-2", Kind::Hls, "Video", "b", false));
    }

    #[test]
    fn files_and_chat_videos_of_one_page_are_not_mixed_up() {
        let i = || item("https://x/get.php?id=1", "https://x/list", Kind::File, Status::Downloading);
        assert!(!found(i(), "https://x/get.php?id=2", "https://x/list", Kind::File, "Video", "b.mp4", false));
        assert!(found(i(), "https://x/get.php?id=1&t=9", "https://x/list", Kind::File, "Video", "A.mp4", false));
        let p = || item("https://fb/v1.mp4?sig=1", "https://chat/t/1", Kind::Pair, Status::Downloading);
        assert!(found(p(), "https://fb/v1.mp4?sig=2", "https://chat/t/1", Kind::Pair, "Video", "z", false));
        assert!(!found(p(), "https://fb/v2.mp4?sig=2", "https://chat/t/1", Kind::Pair, "Video", "z", false));
        // Nothing known about the page: only the same link counts.
        assert!(!found(item("https://x/1", "", Kind::File, Status::Paused), "https://x/2", "", Kind::File, "Video", "a.mp4", false));
    }
}
