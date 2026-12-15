//! The app's settings (settings71.json in the data folder), with the same simple options
//! version 6.1.5 had. At the first start they are read from version 6's settings.json.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where downloads go when no rule says otherwise.
    pub download_dir: String,
    /// Put each file type in its own folder (Video, Music, Compressed...), as IDM does.
    pub sort_by_type: bool,
    /// Show the "Download file info" window (name, folder) before a download starts.
    pub capture_dialog: bool,
    /// Show the progress window while a download runs.
    pub show_progress: bool,
    /// Show the "Download complete" window when a download finishes.
    pub show_complete: bool,
    /// Sites whose downloads never show "Download complete" ("a.com, b.com").
    pub quiet_done_sites: String,
    /// Per-site rules, one per line: `site.com => D:\Folder | 720p`.
    pub folder_rules: String,
    /// Folders remembered from the "Download file info" window: `ext:.zip` or `site:host` → folder.
    pub capture_dirs: BTreeMap<String, String>,
    pub capture_last_dir: String,
    pub default_mode: String,
    pub video_quality: String,
    pub audio_format: String,
    pub max_concurrent_downloads: u32,
    pub connections: u32,
    /// Ask before downloading a file that is already in the list.
    pub ask_redownload: bool,
    pub close_to_tray: bool,
    pub start_with_windows: bool,
    pub confirm_before_exit: bool,
    /// The browser extension takes over the browser's own downloads.
    pub extension_capture: bool,
    pub extension_token: String,
    pub auto_check_updates: bool,
    /// The colours: one of `ui::theme::THEMES` ("Light", "Dark", "Neon"...).
    pub theme: String,
    /// Download complete snoozed until (unix seconds).
    pub complete_snoozed_until: i64,
    pub sidebar_width: f32,
    pub column_widths: Vec<f32>,
    pub show_details: bool,
    pub window_size: Option<[f32; 2]>,
    pub show_preview: bool,
    pub preview_width: f32,
    pub screen_recorder: serde_json::Value,
    pub audio_recorder: serde_json::Value,
    pub editor: serde_json::Value,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            download_dir: paths::default_download_dir().display().to_string(),
            sort_by_type: false,
            capture_dialog: true,
            show_progress: true,
            show_complete: true,
            quiet_done_sites: String::new(),
            folder_rules: String::new(),
            capture_dirs: BTreeMap::new(),
            capture_last_dir: String::new(),
            default_mode: "Video".into(),
            video_quality: "Best available".into(),
            audio_format: "mp3".into(),
            max_concurrent_downloads: 3,
            connections: 8,
            ask_redownload: true,
            close_to_tray: true,
            start_with_windows: false,
            confirm_before_exit: false,
            extension_capture: true,
            extension_token: String::new(),
            auto_check_updates: true,
            theme: "Light".into(),
            complete_snoozed_until: 0,
            sidebar_width: 170.0,
            column_widths: Vec::new(),
            show_details: false,
            window_size: None,
            show_preview: true,
            preview_width: 280.0,
            screen_recorder: serde_json::Value::Null,
            audio_recorder: serde_json::Value::Null,
            editor: serde_json::Value::Null,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let file = paths::data_dir().join("settings71.json");
        let (mut s, mut fresh): (Settings, bool) = match std::fs::read_to_string(&file) {
            Ok(text) => (serde_json::from_str(&text).unwrap_or_default(), false),
            Err(_) => (Self::from_v6().unwrap_or_default(), true),
        };
        if s.extension_token.len() < 16 {
            s.extension_token = crate::util::random_hex(16);
            fresh = true;
        }
        // Kept at once: the browser extension pairs with this token.
        if fresh {
            s.save();
        }
        s.connections = s.connections.clamp(1, 16);
        s.max_concurrent_downloads = s.max_concurrent_downloads.clamp(1, 10);
        s
    }

    pub fn save(&self) {
        let file = paths::data_dir().join("settings71.json");
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = crate::util::write_atomic(&file, text.as_bytes());
        }
    }

    /// Version 6.1.5's settings, read once (its folder rules, remembered folders, token...).
    fn from_v6() -> Option<Self> {
        let file = paths::v6_data_dir()?.join("settings.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        let mut s = Settings::default();
        let str_of = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        let bool_of = |k: &str| v.get(k).and_then(|x| x.as_bool());
        if let Some(d) = str_of("download_dir").filter(|d| !d.is_empty()) {
            s.download_dir = d;
        }
        if let Some(b) = bool_of("capture_dialog") {
            s.capture_dialog = b;
        }
        if let Some(b) = bool_of("close_to_tray") {
            s.close_to_tray = b;
        }
        if let Some(b) = bool_of("start_with_windows") {
            s.start_with_windows = b;
        }
        if let Some(b) = bool_of("confirm_before_exit") {
            s.confirm_before_exit = b;
        }
        if let Some(b) = bool_of("auto_check_updates") {
            s.auto_check_updates = b;
        }
        if let Some(m) = str_of("default_mode") {
            s.default_mode = m;
        }
        if let Some(q) = str_of("video_quality") {
            s.video_quality = q;
        }
        if let Some(a) = str_of("audio_format") {
            s.audio_format = a;
        }
        if let Some(n) = v.get("max_concurrent_downloads").and_then(|x| x.as_u64()) {
            s.max_concurrent_downloads = n as u32;
        }
        s.folder_rules = str_of("folder_rules").unwrap_or_default();
        s.quiet_done_sites = str_of("quiet_done_sites").unwrap_or_default();
        s.capture_last_dir = str_of("capture_last_dir").unwrap_or_default();
        if let Some(map) = v.get("capture_dirs").and_then(|x| x.as_object()) {
            for (k, val) in map {
                if let Some(folder) = val.as_str() {
                    s.capture_dirs.insert(k.clone(), folder.to_string());
                }
            }
        }
        // The token the version 6 extension already holds: it stays paired.
        s.extension_token = str_of("extension_token").unwrap_or_default();
        Some(s)
    }

    pub fn download_dir(&self) -> PathBuf {
        let p = PathBuf::from(&self.download_dir);
        if self.download_dir.trim().is_empty() {
            paths::default_download_dir()
        } else {
            p
        }
    }
}

// ---- Site rules (version 6's format) --------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub host: String,
    pub folder: String,
    pub quality: String,
}

pub const QUALITIES: [&str; 8] =
    ["Best available", "2160p", "1440p", "1080p", "720p", "480p", "360p", "240p"];

pub fn parse_rules(text: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim().to_string();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut quality = String::new();
        if let Some(at) = line.rfind('|') {
            let tail = line[at + 1..].trim().to_string();
            line.truncate(at);
            let tail = if tail.eq_ignore_ascii_case("best") { "Best available".to_string() } else { tail };
            quality = QUALITIES
                .iter()
                .find(|q| q.eq_ignore_ascii_case(&tail))
                .map(|q| q.to_string())
                .unwrap_or_default();
        }
        let (host, folder) = match line.find("=>") {
            Some(at) => (line[..at].to_string(), line[at + 2..].trim().trim_matches('"').to_string()),
            None => (line.clone(), String::new()),
        };
        let host = clean_host(&host);
        if !host.is_empty() {
            rules.push(Rule { host, folder, quality });
        }
    }
    rules
}

pub fn clean_host(s: &str) -> String {
    let s = s.trim().to_lowercase();
    let s = s.trim_start_matches("https://").trim_start_matches("http://");
    let s = s.split('/').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    s.trim_start_matches("www.").to_string()
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()))
        .map(|h| h.trim_start_matches("www.").to_string())
        .unwrap_or_default()
}

pub fn match_rule<'a>(url: &str, rules: &'a [Rule]) -> Option<&'a Rule> {
    let host = host_of(url);
    if host.is_empty() {
        return None;
    }
    rules
        .iter()
        .filter(|r| host == r.host || host.ends_with(&format!(".{}", r.host)))
        .max_by_key(|r| r.host.len())
}

pub fn parse_sites(text: &str) -> Vec<String> {
    let mut sites: Vec<String> = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let h = clean_host(part);
        if !h.is_empty() && !sites.contains(&h) {
            sites.push(h);
        }
    }
    sites
}

pub fn site_listed(host: &str, text: &str) -> bool {
    let host = clean_host(host);
    !host.is_empty()
        && parse_sites(text)
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

pub fn set_site(text: &str, host: &str, listed: bool) -> String {
    let host = clean_host(host);
    let mut sites = parse_sites(text);
    if listed {
        if !host.is_empty() && !site_listed(&host, text) {
            sites.push(host);
        }
    } else {
        sites.retain(|s| !(host == *s || host.ends_with(&format!(".{s}"))));
    }
    sites.join(", ")
}

/// The drive a folder is on when that drive is missing ("H:"), else None.
pub fn missing_drive(folder: &Path) -> Option<String> {
    let mut comps = folder.components();
    if let Some(std::path::Component::Prefix(p)) = comps.next() {
        let root = PathBuf::from(format!("{}\\", p.as_os_str().to_string_lossy()));
        if !root.is_dir() {
            return Some(p.as_os_str().to_string_lossy().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_as_version_6_wrote_them() {
        let rules = parse_rules("example.com => D:\\Videos | 1080p\nyoutube.com => D:\\Music\nother.com | best\n# x");
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].folder, "D:\\Videos");
        assert_eq!(rules[0].quality, "1080p");
        assert_eq!(rules[2].quality, "Best available");
        assert_eq!(match_rule("https://m.youtube.com/watch?v=1", &rules).unwrap().host, "youtube.com");
    }

    #[test]
    fn quiet_sites_add_and_remove() {
        let t = set_site("a.com", "www.b.com", true);
        assert_eq!(t, "a.com, b.com");
        assert!(site_listed("m.b.com", &t));
        assert_eq!(set_site(&t, "a.com", false), "b.com");
    }
}
