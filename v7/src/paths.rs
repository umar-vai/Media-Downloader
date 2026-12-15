//! Where things are kept.

use std::path::PathBuf;
use std::sync::OnceLock;

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// `%APPDATA%\mediadownloader7` (version 7's folder: its tools are already there), or a
/// `data` folder next to the program when that one exists (portable copy).
pub fn data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(d) = env_dir("MD_DATA_DIR") {
            let _ = std::fs::create_dir_all(&d);
            return d;
        }
        if let Some(portable) = exe_dir().map(|d| d.join("data")).filter(|d| d.is_dir()) {
            return portable;
        }
        let base = env_dir("APPDATA").unwrap_or_else(|| std::env::temp_dir());
        let d = base.join("mediadownloader7");
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

pub fn v6_data_dir() -> Option<PathBuf> {
    env_dir("APPDATA").map(|d| d.join("MediaDownloader")).filter(|d| d.is_dir())
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(PathBuf::from)
}

/// The helper programs (yt-dlp, ffmpeg).
pub fn tools_dir() -> PathBuf {
    let d = data_dir().join("tools");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn cookies_dir() -> PathBuf {
    let d = data_dir().join("cookies");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn logs_dir() -> PathBuf {
    let d = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The user's Downloads folder (its real place, even when moved), else ~/Downloads.
pub fn default_download_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(d) = crate::win::known_downloads() {
        return d;
    }
    env_dir("USERPROFILE")
        .map(|h| h.join("Downloads"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The extension folder shipped next to the program (the installer puts it there).
pub fn extension_dir() -> PathBuf {
    exe_dir()
        .map(|d| d.join("extension").join("chromium"))
        .filter(|d| d.join("manifest.json").is_file() || std::fs::create_dir_all(d).is_ok())
        .unwrap_or_else(|| data_dir().join("extension"))
}

pub fn home_dir() -> Option<PathBuf> {
    env_dir("USERPROFILE")
}
