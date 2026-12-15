//! Media Downloader 6 to 7: at the first start of version 7, the finished downloads of version 6
//! (`%APPDATA%\MediaDownloader\history.json`) come into the download list as complete ones, and
//! version 6's "Maximum simultaneous downloads" becomes the main queue's files at once. Once
//! done (or when there is no version 6), a mark in this program's data folder keeps it from
//! running again. Version 6's files are only read, never changed or removed.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Version 6's data folder.
pub fn v6_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    Some(base.join("MediaDownloader"))
}

/// The mark that the import ran.
fn mark(data: &Path) -> PathBuf {
    data.join("imported-from-v6")
}

/// One finished download of version 6.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub url: String,
    pub file: PathBuf,
    pub size: u64,
    pub title: String,
    pub audio: bool,
    pub page: Option<String>,
    pub referer: Option<String>,
    /// When it was added and when it finished, as the list stores times.
    pub added: Option<String>,
    pub finished: Option<String>,
}

/// What version 6 left that version 7 takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub finished: Vec<Finished>,
    pub files_at_once: Option<u32>,
}

/// An ISO 8601 time (`2026-12-14T13:59:03+00:00`) in the list's own format, local time.
fn stamp(iso: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(iso.trim()).ok()?;
    Some(
        t.with_timezone(&chrono::Local)
            .format("%b %d %H:%M:%S %Y")
            .to_string(),
    )
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The finished downloads in version 6's `history.json` text, oldest first.
pub fn read_history(json: &str) -> Vec<Finished> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let items = v
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<Finished> = items
        .iter()
        .filter(|e| text(e, "status").as_deref() == Some("completed"))
        .filter_map(|e| {
            let file = PathBuf::from(text(e, "file_path")?);
            let url = text(e, "source_url")
                .or_else(|| text(e, "page_url"))
                .or_else(|| text(e, "download_url"))?;
            url::Url::parse(&url).ok()?;
            Some(Finished {
                url,
                size: e.get("file_size").and_then(Value::as_u64).unwrap_or(0),
                title: text(e, "title").unwrap_or_default(),
                audio: text(e, "mode").is_some_and(|m| m.eq_ignore_ascii_case("audio")),
                page: text(e, "page_url"),
                referer: text(e, "referer"),
                added: text(e, "created_at")
                    .or_else(|| text(e, "started_at"))
                    .and_then(|t| stamp(&t)),
                finished: text(e, "finished_at").and_then(|t| stamp(&t)),
                file,
            })
        })
        .collect();
    // history.json keeps the newest first; the list adds in the order things happened.
    out.reverse();
    out
}

/// Version 6's "Maximum simultaneous downloads" in its `settings.json` text.
pub fn read_files_at_once(json: &str) -> Option<u32> {
    let v: Value = serde_json::from_str(json).ok()?;
    let n = v.get("max_concurrent_downloads")?.as_u64()?;
    Some(n.clamp(1, 99) as u32)
}

/// What to import, when it hasn't been yet: `None` once done, or with no version 6.
pub fn pending(data: &Path) -> Option<Found> {
    if mark(data).exists() {
        return None;
    }
    let dir = v6_dir()?;
    let history = std::fs::read_to_string(dir.join("history.json")).unwrap_or_default();
    let settings = std::fs::read_to_string(dir.join("settings.json")).unwrap_or_default();
    let found = Found {
        finished: read_history(&history),
        files_at_once: read_files_at_once(&settings),
    };
    if found == Found::default() {
        // No version 6 here: nothing to do now or later.
        let _ = std::fs::create_dir_all(data);
        let _ = std::fs::write(mark(data), b"none\n");
        return None;
    }
    Some(found)
}

/// Version 6's per-site choices in its `settings.json` text: each site's folder (its Options →
/// Save To rules, then the folders its New download window remembered for a site, which came
/// first there) and the sites set to finish without Download complete.
pub fn read_sites(json: &str) -> (Vec<(String, String)>, Vec<String>) {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Default::default();
    };
    let mut lines = v
        .get("folder_rules")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if let Some(dirs) = v.get("capture_dirs").and_then(Value::as_object) {
        for (key, dir) in dirs {
            if let (Some(site), Some(dir)) = (key.strip_prefix("site:"), dir.as_str()) {
                lines.push_str(&format!("\n{site} => {dir}"));
            }
        }
    }
    let quiet = v
        .get("quiet_done_sites")
        .and_then(Value::as_str)
        .unwrap_or_default();
    (
        crate::sites::parse_folders(&lines),
        crate::sites::parse_quiet(quiet),
    )
}

/// Version 6's per-site choices, once (a mark of their own: version 7.0.0 imported the rest
/// without them).
pub fn pending_sites(data: &Path) -> Option<(Vec<(String, String)>, Vec<String>)> {
    let mark = data.join("imported-sites-from-v6");
    if mark.exists() {
        return None;
    }
    let _ = std::fs::create_dir_all(data);
    let _ = std::fs::write(&mark, b"1\n");
    let settings = std::fs::read_to_string(v6_dir()?.join("settings.json")).ok()?;
    let found = read_sites(&settings);
    (found != Default::default()).then_some(found)
}

/// Note that the import ran, with how many downloads came.
pub fn done(data: &Path, added: usize) {
    let _ = std::fs::create_dir_all(data);
    let _ = std::fs::write(mark(data), format!("{added}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_come_with_the_remembered_folders_last() {
        let (folders, quiet) = read_sites(
            r#"{"folder_rules": "pornhub.com => H:\\video\\trans\nyoutube.com => H:\\video",
                "capture_dirs": {"site:www.pornhub.com": "D:\\video\\trans", "ext:.zip": "H:\\z"},
                "quiet_done_sites": "pornhub.com, xvideos.com"}"#,
        );
        assert_eq!(
            folders,
            vec![
                ("youtube.com".to_owned(), "H:\\video".to_owned()),
                ("pornhub.com".to_owned(), "D:\\video\\trans".to_owned()),
            ]
        );
        assert_eq!(quiet, vec!["pornhub.com", "xvideos.com"]);
    }

    const HISTORY: &str = r#"{"version": 1, "items": [
        {"status": "completed", "file_path": "D:\\video\\b.mp4", "source_url": "https://example.com/b",
         "title": "B", "mode": "Video", "file_size": 2048, "created_at": "2026-12-14T13:59:03+00:00",
         "finished_at": "2026-12-14T14:00:00+00:00", "page_url": "https://example.com/b", "referer": ""},
        {"status": "failed", "file_path": "D:\\video\\x.mp4", "source_url": "https://example.com/x"},
        {"status": "completed", "file_path": "D:\\music\\a.mp3", "source_url": "https://example.com/a",
         "title": "A", "mode": "Audio", "file_size": 10},
        {"status": "completed", "file_path": "", "source_url": "https://example.com/none"},
        {"status": "completed", "file_path": "D:\\y.mp4", "source_url": "not a link"}
    ]}"#;

    #[test]
    fn finished_downloads_come_oldest_first_and_failed_ones_stay_out() {
        let got = read_history(HISTORY);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].title, "A");
        assert!(got[0].audio);
        assert_eq!(got[1].title, "B");
        assert_eq!(got[1].size, 2048);
        assert_eq!(got[1].referer, None, "an empty referer is none");
        assert!(got[1].added.as_deref().is_some_and(|s| s.ends_with("2026")));
        assert!(crate::model::stamp_time(got[1].added.as_deref().unwrap()).is_some());
    }

    #[test]
    fn unreadable_files_import_nothing() {
        assert!(read_history("not json").is_empty());
        assert_eq!(read_files_at_once("{}"), None);
        assert_eq!(read_files_at_once(r#"{"max_concurrent_downloads": 6}"#), Some(6));
        assert_eq!(read_files_at_once(r#"{"max_concurrent_downloads": 500}"#), Some(99));
    }
}
