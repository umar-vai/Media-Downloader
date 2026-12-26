//! The helper programs: yt-dlp (reads video sites) and ffmpeg (joins video and audio, records
//! the screen). Kept in `<data>\tools`, where version 7.0 already put yt-dlp; fetched from
//! their GitHub releases when missing, and yt-dlp kept up to date (sites change often). deno,
//! which yt-dlp solves YouTube's puzzles with, is fetched only when a video needs it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use crate::paths;

#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;

/// A command that opens no console window.
pub fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(NO_WINDOW);
    }
    c
}

static BUSY: Mutex<()> = Mutex::new(());

// ---- yt-dlp ---------------------------------------------------------------------------------

fn ytdlp_root() -> PathBuf {
    paths::tools_dir().join("yt-dlp")
}

/// yt-dlp's program, if it is here.
pub fn ytdlp_here() -> Option<PathBuf> {
    let root = ytdlp_root();
    let current: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("current.json")).ok()?).ok()?;
    let exe = PathBuf::from(current.get("exe")?.as_str()?);
    if exe.is_file() {
        return Some(exe);
    }
    let v = current.get("version")?.as_str()?;
    let exe = root.join(v).join("yt-dlp.exe");
    exe.is_file().then_some(exe)
}

pub fn ytdlp_version() -> Option<String> {
    let root = ytdlp_root();
    let current: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("current.json")).ok()?).ok()?;
    current.get("version")?.as_str().map(str::to_string)
}

/// yt-dlp, fetched first when it isn't here. `status` says what happens meanwhile.
pub fn ytdlp(status: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if let Some(p) = ytdlp_here() {
        return Ok(p);
    }
    let _guard = BUSY.lock();
    if let Some(p) = ytdlp_here() {
        return Ok(p);
    }
    status("Getting yt-dlp (once)...");
    install_ytdlp(None)
}

/// The latest yt-dlp release's tag ("2026.12.12").
pub fn ytdlp_latest() -> Result<String, String> {
    let agent = crate::engine::http::agent();
    let r = agent
        .get("https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest")
        .set("User-Agent", "MediaDownloader")
        .call()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_reader(r.into_reader()).map_err(|e| e.to_string())?;
    v.get("tag_name").and_then(|t| t.as_str()).map(str::to_string).ok_or_else(|| "no release".into())
}

/// Download yt-dlp's Windows folder build (starts faster than the one-file build).
pub fn install_ytdlp(version: Option<String>) -> Result<PathBuf, String> {
    let version = match version {
        Some(v) => v,
        None => ytdlp_latest().unwrap_or_else(|_| "latest".into()),
    };
    let url = if version == "latest" {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_win.zip".to_string()
    } else {
        format!("https://github.com/yt-dlp/yt-dlp/releases/download/{version}/yt-dlp_win.zip")
    };
    let root = ytdlp_root();
    let zip = root.join("yt-dlp_win.zip");
    fetch(&url, &zip)?;
    let dir = root.join(&version);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    unzip(&zip, &dir)?;
    let _ = std::fs::remove_file(&zip);
    let exe = find_file(&dir, "yt-dlp.exe").ok_or("yt-dlp.exe was not in the download")?;
    let current = serde_json::json!({ "version": version, "exe": exe });
    std::fs::write(root.join("current.json"), serde_json::to_string_pretty(&current).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    // Older versions go.
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            if e.path().is_dir() && e.file_name().to_string_lossy() != version {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(exe)
}

/// Fetch yt-dlp on a new computer before the first link needs it (in the background).
pub fn prepare_ytdlp() {
    if let Err(e) = ytdlp(&|_| {}) {
        crate::util::log(&format!("yt-dlp couldn't be fetched yet: {e}"));
    }
}

/// Check for a newer yt-dlp once a day (in the background).
pub fn update_ytdlp_if_old() {
    let stamp = paths::tools_dir().join("yt-dlp-checked");
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 24 * 3600);
    if fresh || ytdlp_here().is_none() {
        return;
    }
    let _ = std::fs::write(&stamp, b"");
    if let Ok(latest) = ytdlp_latest() {
        if ytdlp_version().as_deref() != Some(latest.as_str()) {
            let _guard = BUSY.lock();
            let _ = install_ytdlp(Some(latest));
        }
    }
}

// ---- ffmpeg ---------------------------------------------------------------------------------

/// MDM's own ffmpeg build (github.com/umar-vai/mdm-ffmpeg), as version 7.0 installs it.
const FFMPEG_ZIP: &str = "https://github.com/umar-vai/mdm-ffmpeg/releases/download/9.1-20261207/mdm-ffmpeg-9.1-20261207-win64.zip";
const FFMPEG_SHA256: &str = "1f8b4d3c95e621a3ddc03c77dd4b082d3620f2233c4696f444789fa8bc2be1fd";

pub fn ffmpeg_here() -> Option<PathBuf> {
    let beside = paths::exe_dir().map(|d| d.join("ffmpeg").join("ffmpeg.exe"));
    if let Some(p) = beside.filter(|p| p.is_file()) {
        return Some(p);
    }
    let own = paths::tools_dir().join("ffmpeg");
    if let Some(p) = find_file(&own, "ffmpeg.exe") {
        return Some(p);
    }
    which("ffmpeg.exe")
}

pub fn ffmpeg(status: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if let Some(p) = ffmpeg_here() {
        return Ok(p);
    }
    let _guard = BUSY.lock();
    if let Some(p) = ffmpeg_here() {
        return Ok(p);
    }
    // The installer may have left its zip beside the program.
    let dir = paths::tools_dir().join("ffmpeg");
    let bundled = paths::exe_dir().map(|d| d.join("ffmpeg").join("ffmpeg.zip")).filter(|p| p.is_file());
    let zip = match bundled {
        Some(z) => z,
        None => {
            status("Getting ffmpeg (once)...");
            let z = paths::tools_dir().join("ffmpeg.zip");
            fetch(FFMPEG_ZIP, &z)?;
            if sha256_file(&z)? != FFMPEG_SHA256 {
                let _ = std::fs::remove_file(&z);
                return Err("The ffmpeg download didn't match its checksum".into());
            }
            z
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    unzip(&zip, &dir)?;
    if zip.starts_with(paths::tools_dir()) {
        let _ = std::fs::remove_file(&zip);
    }
    find_file(&dir, "ffmpeg.exe").ok_or_else(|| "ffmpeg.exe was not in the download".into())
}

pub fn ffprobe() -> Option<PathBuf> {
    let f = ffmpeg_here()?;
    let p = f.with_file_name("ffprobe.exe");
    p.is_file().then_some(p)
}

// ---- deno -----------------------------------------------------------------------------------

/// The JavaScript runtime yt-dlp looks for. Without one, some of the links YouTube gives are
/// refused (HTTP 403).
const DENO_ZIP: &str = "https://github.com/denoland/deno/releases/download/v2.9.10/deno-x86_64-pc-windows-msvc.zip";
const DENO_SHA256: &str = "a450f28de01bcad49005eb4a1963883e871c19a0a1f642292882e5d079f3482d";

pub fn deno_here() -> Option<PathBuf> {
    let own = paths::tools_dir().join("deno").join("deno.exe");
    if own.is_file() {
        return Some(own);
    }
    which("deno.exe")
}

pub fn deno(status: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if let Some(p) = deno_here() {
        return Ok(p);
    }
    let _guard = BUSY.lock();
    if let Some(p) = deno_here() {
        return Ok(p);
    }
    status("Getting deno for YouTube (once)...");
    let zip = paths::tools_dir().join("deno.zip");
    fetch(DENO_ZIP, &zip)?;
    if sha256_file(&zip)? != DENO_SHA256 {
        let _ = std::fs::remove_file(&zip);
        return Err("The deno download didn't match its checksum".into());
    }
    // Unpacked aside and then moved, so a half-written program is never taken for the real one.
    let new = paths::tools_dir().join("deno-new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    unzip(&zip, &new)?;
    let _ = std::fs::remove_file(&zip);
    let dir = paths::tools_dir().join("deno");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&new, &dir).map_err(|e| e.to_string())?;
    deno_here().ok_or_else(|| "deno.exe was not in the download".into())
}

// ---- helpers --------------------------------------------------------------------------------

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
    })
}

pub fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            dirs.push(p);
        } else if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) {
            return Some(p);
        }
    }
    dirs.iter().find_map(|d| find_file(d, name))
}

/// Download `url` to `to` (a helper or an update).
pub fn fetch(url: &str, to: &Path) -> Result<(), String> {
    let agent = crate::engine::http::agent();
    let resp = agent
        .get(url)
        .set("User-Agent", "MediaDownloader")
        .call()
        .map_err(|e| format!("Couldn't download {url}: {e}"))?;
    if let Some(dir) = to.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = to.with_extension("download");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    std::io::copy(&mut resp.into_reader(), &mut f).map_err(|e| format!("The download broke: {e}"))?;
    drop(f);
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

/// Unpack a zip with Windows' own tar (Windows 10 1803 and later).
pub fn unzip(zip: &Path, to: &Path) -> Result<(), String> {
    let tar = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("tar.exe"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("tar.exe"));
    let out = command(&tar)
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(to)
        .output()
        .map_err(|e| format!("Couldn't unpack: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("Couldn't unpack: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| e.to_string())?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
