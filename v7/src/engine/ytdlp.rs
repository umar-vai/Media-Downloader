//! Video sites through yt-dlp (run as a program, as version 6 used it as a library): reading a
//! page's title and qualities, and downloading with the browser's cookies and headers.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::tools::{self, command};
use super::{Live, Request, stopped};
use crate::model::Item;

/// What a video page holds.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub title: String,
    pub duration: f64,
    /// Heights, highest first: 1080, 720...
    pub heights: Vec<u32>,
    pub extractor: String,
    /// The size of the best video, when the site says it.
    pub size: Option<u64>,
    pub playlist_count: usize,
    /// A picture of the video (a JPEG where the site has one).
    pub thumbnail: String,
    pub uploader: String,
}

fn base_args(item: &Item, url: &str) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--no-config".into(),
        "--no-warnings".into(),
        "--encoding".into(),
        "utf-8".into(),
        "--no-playlist".into(),
        "--socket-timeout".into(),
        "30".into(),
    ];
    if !item.cookie_file.is_empty() && std::path::Path::new(&item.cookie_file).is_file() {
        a.push("--cookies".into());
        a.push(item.cookie_file.clone());
    }
    let referer = if !item.referer.is_empty() { &item.referer } else { &item.page_url };
    if referer.starts_with("http") && referer != url {
        a.push("--referer".into());
        a.push(referer.clone());
    }
    for (k, v) in &item.headers {
        if ["user-agent", "origin", "accept-language"].iter().any(|x| k.eq_ignore_ascii_case(x)) && !v.contains(['\r', '\n']) {
            a.push("--add-headers".into());
            a.push(format!("{k}:{v}"));
        }
    }
    // The same way out as the browser and the app's own downloads: Windows' proxy, or direct
    // ("" also keeps yt-dlp off a proxy that is set but not running).
    a.push("--proxy".into());
    a.push(super::proxy::for_url(url).unwrap_or_default());
    if let Some(f) = tools::ffmpeg_here() {
        a.push("--ffmpeg-location".into());
        a.push(f.display().to_string());
    }
    if let Some(d) = tools::deno_here().filter(|_| is_youtube(url)) {
        a.push("--js-runtimes".into());
        a.push(format!("deno:{}", d.display()));
    }
    a
}

fn is_youtube(url: &str) -> bool {
    let host = crate::settings::host_of(url);
    ["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// The ways to a video. YouTube has two:
/// - `Full` is yt-dlp's own choice of players. With deno its links are good and one connection
///   brings the whole file; without deno it is left with links that are often refused (HTTP 403).
/// - `Quick` asks as one kind of player (yt-dlp's "visionos") that needs no JavaScript puzzle
///   solved: about 2 seconds instead of 7 to 10, so pages are read this way. For downloading it
///   is the second choice: its plain links are the refused ones, and its streams in pieces
///   (HLS) take a new connection for each piece, which YouTube at times cuts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Quick,
    Full,
}

const QUICK_PLAYER: &str = "youtube:player_client=visionos";
const QUICK_PIECES: u32 = 3;

/// The quick player takes no sign-in, and is not the browser the headers came from.
fn without_browser(item: &Item) -> Item {
    let mut plain = item.clone();
    plain.cookie_file.clear();
    plain.headers.clear();
    plain
}

/// The next way is worth trying: not when the user stopped it, or when it is the connection
/// (the same way is then tried again, and carries on from its parts).
fn other_way_may_help(e: &str) -> bool {
    e != super::STOPPED && e != STALLED && !network_hiccup(e)
}

/// Go through the ways until one gives the video; the last one's error is the one told.
fn by_routes<T>(routes: &[Route], mut go: impl FnMut(Route) -> Result<T, String>) -> Result<T, String> {
    let mut r = Err("The video could not be read".to_string());
    for route in routes {
        r = go(*route);
        match &r {
            Err(e) if other_way_may_help(e) => crate::util::log(&format!("yt-dlp, {route:?}: {e}")),
            _ => break,
        }
    }
    r
}

/// yt-dlp read the page but found no video in it: often a matter of the sign-in.
pub fn formats_missing(e: &str) -> bool {
    let e = e.to_lowercase();
    ["no video formats", "empty media response", "requested format is not available", "only images are available", "no video could be found", "sign in to confirm"]
        .iter()
        .any(|m| e.contains(m))
}

/// Read a page: its title, qualities and size (`yt-dlp -J`). With the browser's cookies first;
/// when that finds no video, without them (public posts read fine that way).
pub fn analyze(item: &Item, url: &str) -> Result<Info, String> {
    if is_youtube(url) {
        // Any trouble here (also a slow answer) is left to the full reading below.
        match analyze_once(&without_browser(item), url, Route::Quick) {
            Ok(i) if !i.heights.is_empty() || i.playlist_count > 0 => {
                // The download will want deno: on a new computer it is fetched meanwhile.
                if tools::deno_here().is_none() {
                    std::thread::spawn(|| tools::deno(&|_| {}));
                }
                return Ok(i);
            }
            Ok(_) => {}
            Err(e) => crate::util::log(&format!("yt-dlp, quick reading: {e}")),
        }
    }
    match analyze_once(item, url, Route::Full) {
        Err(e) if formats_missing(&e) && !item.cookie_file.is_empty() => {
            let mut plain = item.clone();
            plain.cookie_file.clear();
            analyze_once(&plain, url, Route::Full).map_err(|e2| if formats_missing(&e2) { e } else { e2 })
        }
        other => other,
    }
}

fn analyze_once(item: &Item, url: &str, route: Route) -> Result<Info, String> {
    let exe = tools::ytdlp(&|_| {})?;
    let mut c = command(&exe);
    c.args(base_args(item, url)).arg("-J").arg("--flat-playlist");
    let mut limit = Duration::from_secs(60);
    if route == Route::Quick {
        // The plain links tell every quality and size: the streams' own lists aren't needed.
        c.args(["--extractor-args", &format!("{QUICK_PLAYER};skip=hls,dash")]);
        limit = Duration::from_secs(20);
    }
    c.arg("--").arg(url);
    let out = run_with_timeout(c, limit)?;
    if !out.0 {
        return Err(clean_error(&out.2));
    }
    let v: serde_json::Value = serde_json::from_str(&out.1).map_err(|_| clean_error(&out.2))?;
    let mut info = Info {
        title: v.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string(),
        duration: v.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0),
        extractor: v.get("extractor_key").and_then(|t| t.as_str()).unwrap_or("").to_string(),
        uploader: v.get("uploader").or_else(|| v.get("channel")).and_then(|t| t.as_str()).unwrap_or("").to_string(),
        thumbnail: pick_thumbnail(&v),
        ..Default::default()
    };
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        info.playlist_count = entries.len();
    }
    let mut best: Option<(u32, u64)> = None;
    if let Some(formats) = v.get("formats").and_then(|f| f.as_array()) {
        for f in formats {
            let h = f.get("height").and_then(|h| h.as_u64()).unwrap_or(0) as u32;
            let vcodec = f.get("vcodec").and_then(|c| c.as_str()).unwrap_or("");
            if h > 0 && vcodec != "none" && !info.heights.contains(&h) {
                info.heights.push(h);
            }
            let size = f.get("filesize").or_else(|| f.get("filesize_approx")).and_then(|s| s.as_u64());
            if let Some(s) = size {
                if best.is_none_or(|(bh, _)| h >= bh) {
                    best = Some((h, s));
                }
            }
        }
    }
    info.heights.sort_unstable_by(|a, b| b.cmp(a));
    info.size = best.map(|b| b.1);
    Ok(info)
}

/// The video's picture: a JPEG or PNG of a fair size (WebP only when there is nothing else).
fn pick_thumbnail(v: &serde_json::Value) -> String {
    let mut best: Option<(i64, String)> = None;
    if let Some(list) = v.get("thumbnails").and_then(|t| t.as_array()) {
        for t in list {
            let Some(url) = t.get("url").and_then(|u| u.as_str()) else { continue };
            let w = t.get("width").and_then(|w| w.as_i64()).unwrap_or(0);
            let lower = url.to_lowercase();
            let webp = lower.contains(".webp") || lower.contains("_webp");
            // Near 480 px wide is enough for the pane; a WebP counts less.
            let score = 10_000 - (w - 480).abs() - if webp { 5_000 } else { 0 } - if w == 0 { 3_000 } else { 0 };
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, url.to_string()));
            }
        }
    }
    best.map(|b| b.1)
        .or_else(|| v.get("thumbnail").and_then(|t| t.as_str()).map(String::from))
        .unwrap_or_default()
}

fn run_with_timeout(c: std::process::Command, limit: Duration) -> Result<(bool, String, String), String> {
    run_until(c, limit, &AtomicBool::new(false))
}

fn run_until(mut c: std::process::Command, limit: Duration, stop: &AtomicBool) -> Result<(bool, String, String), String> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("yt-dlp couldn't start: {e}"))?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut o) = out {
            let _ = std::io::Read::read_to_string(&mut o, &mut s);
        }
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut o) = err {
            let _ = std::io::Read::read_to_string(&mut o, &mut s);
        }
        s
    });
    let start = std::time::Instant::now();
    let ok = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.success();
        }
        if start.elapsed() > limit {
            kill_tree(&mut child);
            return Err("Reading the page took too long".into());
        }
        if stopped(stop) {
            kill_tree(&mut child);
            return Err(super::STOPPED.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok((ok, t_out.join().unwrap_or_default(), t_err.join().unwrap_or_default()))
}

/// yt-dlp's error, short and readable.
pub fn clean_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|l| l.contains("ERROR"))
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("The video could not be read");
    let line = line.trim().trim_start_matches("ERROR:").trim();
    // "[instagram] abc: Requested content is not available" → the message.
    let line = match line.strip_prefix('[') {
        Some(rest) => rest.split_once("] ").map(|(_, m)| m).unwrap_or(rest),
        None => line,
    };
    let line = match line.split_once(": ") {
        Some((id, msg)) if !id.contains(' ') && id.len() < 40 => msg,
        _ => line,
    };
    // yt-dlp's own advice to its users is not for this app's.
    let line = line.split("; please report this issue").next().unwrap_or(line);
    let mut s: String = line.chars().take(300).collect();
    if s.contains("Sign in") || s.contains("login") || s.contains("cookies") {
        s.push_str(" (open the page in your browser while signed in, then click the app's icon on the video)");
    }
    s
}

/// The page's video as one plain file link (Eporner's MP4s), for the app's own engine to fetch
/// over many connections; None when the video comes in pieces or as separate video and sound.
pub fn direct_link(item: &Item, page: &str, stop: &AtomicBool) -> Result<Option<String>, String> {
    let nap = |secs: u64| {
        let until = std::time::Instant::now() + Duration::from_secs(secs);
        while std::time::Instant::now() < until && !stopped(stop) {
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let mut r = direct_link_once(item, page, stop);
    for wait in [2, 5, 10] {
        match &r {
            // The page came, what its player asks for didn't: soon after it usually does.
            Err(e) if page_hiccup(e) => nap(wait),
            Err(e) if network_hiccup(e) => {
                super::proxy::avoid(page);
                nap(wait);
            }
            _ => break,
        }
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        r = direct_link_once(item, page, stop);
    }
    r
}

/// The site answered a page's player with a web page (an error or a check) instead of its data.
fn page_hiccup(e: &str) -> bool {
    // Its server overloaded for a moment (HTTP 500 to 504) is the same.
    e.contains("Failed to parse JSON") || e.contains("HTTP Error 50")
}

fn direct_link_once(item: &Item, page: &str, stop: &AtomicBool) -> Result<Option<String>, String> {
    let exe = tools::ytdlp(&|_| {})?;
    let mut c = command(&exe);
    c.args(base_args(item, page)).arg("-J").args(["-f", &format_for(page, &item.quality)]).arg("--").arg(page);
    let out = run_until(c, Duration::from_secs(90), stop)?;
    if !out.0 {
        return Err(clean_error(&out.2));
    }
    let v: serde_json::Value = serde_json::from_str(&out.1).map_err(|_| clean_error(&out.2))?;
    Ok(plain_file_of(&v))
}

fn plain_file_of(v: &serde_json::Value) -> Option<String> {
    if v.get("requested_formats").is_some_and(|f| f.as_array().is_some_and(|a| a.len() > 1)) {
        return None;
    }
    let protocol = v.get("protocol").and_then(|p| p.as_str()).unwrap_or("");
    let url = v.get("url").and_then(|u| u.as_str())?;
    (protocol == "https" || protocol == "http").then(|| url.to_string())
}

/// Version 6's format choice: a height limit, MP4 first, separate audio merged in.
pub fn format_for(url: &str, quality: &str) -> String {
    let youtube = is_youtube(url);
    let height: Option<u32> = quality.trim_end_matches('p').parse().ok();
    match (youtube, height) {
        (true, None) => "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b".into(),
        (true, Some(h)) => format!(
            "bv*[height<={h}][ext=mp4]+ba[ext=m4a]/b[height<={h}][ext=mp4]/bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b"
        ),
        (false, None) => "bv*+ba/b/bv*".into(),
        (false, Some(h)) => format!("bv*[height<=?{h}]+ba/b[height<=?{h}]/bv*+ba/b/bv*"),
    }
}

/// The quick way's formats: streams in pieces only, video and sound apart.
fn quick_format(quality: &str) -> String {
    match quality.trim_end_matches('p').parse::<u32>() {
        Ok(h) => format!("bv*[height<={h}][protocol^=m3u8]+ba[protocol^=m3u8]"),
        Err(_) => "bv*[protocol^=m3u8]+ba[protocol^=m3u8]".into(),
    }
}

/// A stream partly here (yt-dlp keeps its place in a `.ytdl`): the quick way began it, and only
/// that way carries on from it.
fn stream_part_here(item: &Item) -> bool {
    temp_files(item).iter().any(|f| f.extension().is_some_and(|e| e == "ytdl"))
}

fn download_from(req: &Request, url: &str, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    if !is_youtube(url) {
        return download_by(req, url, Route::Full, live, stop);
    }
    // Before the way is chosen: a stream that lost its place isn't one to carry on.
    forget_broken_part(&req.item, live);
    let routes = if stream_part_here(&req.item) { [Route::Quick, Route::Full] } else { [Route::Full, Route::Quick] };
    by_routes(&routes, |route| {
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        if route == Route::Quick {
            let mut plain = req.clone();
            plain.item = without_browser(&req.item);
            return download_by(&plain, url, route, live, stop);
        }
        if let Err(e) = tools::deno(&|s| set(live, |l| l.stage = s.to_string())) {
            crate::util::log(&format!("deno: {e}"));
        }
        download_by(req, url, route, live, stop)
    })
}

pub fn download(req: &Request, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    // A stalled yt-dlp (a proxy or a site that stops sending) is started again: it carries on.
    let mut r = download_from(req, &req.item.url, live, stop);
    for _ in 0..2 {
        if !matches!(&r, Err(e) if e == STALLED) || stopped(stop) {
            break;
        }
        set(live, |l| l.stage = "No data for a while: trying again...".into());
        r = download_from(req, &req.item.url, live, stop);
    }
    // A connection that timed out or dropped (a busy VPN or proxy): once more after a pause.
    if matches!(&r, Err(e) if network_hiccup(e)) && !stopped(stop) {
        // Through the proxy: the next try goes direct.
        let direct = super::proxy::avoid(&req.item.url);
        set(live, |l| l.stage = if direct { "The proxy is not answering: trying direct...".into() } else { "The connection dropped: trying again...".into() });
        std::thread::sleep(Duration::from_secs(3));
        if !stopped(stop) {
            r = download_from(req, &req.item.url, live, stop);
        }
    }
    // A signed-in session can get a page with no video (Instagram's "No video formats found",
    // YouTube's sign-in checks) where the public page has it: once more without the cookies.
    if matches!(&r, Err(e) if formats_missing(e)) && !stopped(stop) && !req.item.cookie_file.is_empty() {
        set(live, |l| l.stage = "Trying again without the browser's sign-in...".into());
        let mut plain = req.clone();
        plain.item.cookie_file.clear();
        r = download_from(&plain, &plain.item.url, live, stop);
    }
    match r {
        Err(e) if !stopped(stop) && !req.item.fallback_url.is_empty() && e != super::STOPPED => {
            set(live, |l| l.stage = "Trying the page instead...".into());
            download_from(req, &req.item.fallback_url, live, stop)
        }
        other => other,
    }
}

/// A network error that may well pass: a timeout, a dropped connection or handshake.
fn network_hiccup(e: &str) -> bool {
    let e = e.to_lowercase();
    ["timed out", "handshake", "connection reset", "connection aborted", "remotedisconnected", "eof occurred", "unexpected_eof", "temporarily unavailable"]
        .iter()
        .any(|m| e.contains(m))
}

const STALLED: &str = "No data came for 90 seconds (the connection stalled). Resume to try again.";
const STALL_AFTER: Duration = Duration::from_secs(90);

fn set(live: &Arc<Mutex<Live>>, f: impl FnOnce(&mut Live)) {
    if let Ok(mut l) = live.lock() {
        f(&mut l);
    }
}

/// The name yt-dlp is given for a download, without its extension.
fn stem_of(item: &Item) -> String {
    let n = &item.name;
    let ext = crate::util::ext_of(n);
    let known = [".mp4", ".mkv", ".webm", ".mp3", ".m4a", ".opus", ".flac", ".wav", ".mov"];
    let stem = if known.contains(&ext.as_str()) { n[..n.len() - ext.len()].to_string() } else { n.clone() };
    crate::util::clean_filename(&stem, "video")
}

/// yt-dlp's files of this download in its temporary folder (`<stem>.….part`, `.ytdl`,
/// `.part-FragN`).
fn temp_files(item: &Item) -> Vec<PathBuf> {
    let dir = item.folder.join(".mdtemp");
    let prefix = format!("{}.", stem_of(item));
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with(&prefix) && (n.contains(".part") || n.ends_with(".ytdl"))
        })
        .map(|e| e.path())
        .collect()
}

/// Remove what yt-dlp left of this download (the app's own engine downloads it instead).
pub fn remove_leftovers(item: &Item) {
    for f in temp_files(item) {
        let _ = std::fs::remove_file(f);
    }
    drop(TempDir::of(item));
}

/// yt-dlp's temporary folder, shared by every download into the same folder. It is removed
/// with the last download using it: gone earlier, another yt-dlp just about to write there
/// fails ("unable to open for writing: No such file or directory").
struct TempDir(PathBuf);

static TEMP_USERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

impl TempDir {
    fn of(item: &Item) -> Self {
        let dir = item.folder.join(".mdtemp");
        if let Ok(mut u) = TEMP_USERS.lock() {
            u.push(dir.clone());
        }
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let Ok(mut u) = TEMP_USERS.lock() else { return };
        if let Some(i) = u.iter().position(|d| *d == self.0) {
            u.swap_remove(i);
        }
        if !u.contains(&self.0) {
            // Only when it is empty: a stopped download's parts stay for Resume.
            let _ = std::fs::remove_dir(&self.0);
        }
    }
}

/// A stream yt-dlp fetches in pieces keeps its place in a `.ytdl` file. When that file is
/// broken or gone (Windows shut down, or the program was ended, while yt-dlp wrote it), yt-dlp
/// starts again from the first piece but adds it to the end of the old `.part`: the file grows
/// past its real size and the video is broken. Such a `.part` is removed first, so the download
/// starts clean instead.
fn drop_broken_resume(item: &Item) -> bool {
    let files = temp_files(item);
    let mut dropped = false;
    for part in files.iter().filter(|f| f.extension().is_some_and(|e| e == "part")) {
        let name = part.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // A piece's own file (`x.part-Frag12.part`): not a download.
        if name.contains(".part-Frag") {
            continue;
        }
        let base = &name[..name.len() - ".part".len()];
        let ytdl = part.with_file_name(format!("{base}.ytdl"));
        let frag_prefix = format!("{name}-Frag");
        let frags: Vec<&PathBuf> = files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&frag_prefix)))
            .collect();
        let state_ok = std::fs::read_to_string(&ytdl)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.pointer("/downloader/current_fragment/index").and_then(|i| i.as_u64()))
            .is_some();
        let pieced = ytdl.exists() || !frags.is_empty();
        if pieced && !state_ok {
            crate::util::log(&format!("yt-dlp's place in {name} was lost: starting it again"));
            let _ = std::fs::remove_file(part);
            let _ = std::fs::remove_file(&ytdl);
            for f in frags {
                let _ = std::fs::remove_file(f);
            }
            dropped = true;
        }
    }
    dropped
}

fn forget_broken_part(item: &Item, live: &Arc<Mutex<Live>>) {
    if drop_broken_resume(item) {
        set(live, |l| {
            l.downloaded = 0;
            l.stage = "The saved part was broken: starting again...".into();
        });
    }
}

fn download_by(req: &Request, url: &str, route: Route, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    let item = &req.item;
    let exe = tools::ytdlp(&|s| set(live, |l| l.stage = s.to_string()))?;
    // Joining video and audio needs ffmpeg.
    let _ = tools::ffmpeg(&|s| set(live, |l| l.stage = s.to_string()));
    let audio = item.mode == "Audio";
    let temp = TempDir::of(item);
    forget_broken_part(item, live);
    let stem = stem_of(item).replace('%', "%%");
    let mut c = command(&exe);
    c.args(base_args(item, url));
    c.args(["--newline", "--progress", "--no-quiet", "--no-simulate", "--no-mtime", "--continue"]);
    // As many pieces at once as the site is known to take (gate.rs remembers it); a site that
    // says "too many requests" is waited for, longer each time, instead of giving up.
    let fragments = super::gate::limit(url).map_or(req.connections, |l| (l as u32).min(req.connections)).clamp(1, 16);
    // YouTube cuts or leaves hanging one of many connections at once.
    let quick = route == Route::Quick;
    let fragments = if quick { fragments.min(QUICK_PIECES) } else { fragments };
    c.args(["--concurrent-fragments", &fragments.to_string()]);
    c.args(["--retries", "10", "--fragment-retries", "20"]);
    c.args(["--retry-sleep", "http:exp=2:60", "--retry-sleep", "fragment:exp=2:60"]);
    if super::counts_addresses(url) {
        // Its "not available" video (642 KB) in place of the real one is not saved.
        c.args(["--min-filesize", "700k"]);
    }
    c.args(["--progress-template", "download:MDP %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.fragment_index)s %(progress.fragment_count)s %(info.format_id)s"]);
    c.args(["--print", "after_move:MDFILE %(filepath)s"]);
    c.args(["-P", &item.folder.display().to_string()]);
    c.args(["-P", &format!("temp:{}", item.folder.join(".mdtemp").display())]);
    c.args(["-o", &format!("{stem}.%(ext)s")]);
    if quick {
        // H.264 where there is a choice at the same size: it plays everywhere.
        c.args(["--extractor-args", QUICK_PLAYER, "-S", "res,fps,vcodec:h264"]);
        // A piece left hanging is asked for again soon (the pieces are small).
        c.args(["--socket-timeout", "10"]);
    }
    if audio {
        let codec = match item.audio_format.as_str() {
            "m4a" | "flac" | "opus" | "wav" | "mp3" => item.audio_format.as_str(),
            _ => "mp3",
        };
        c.args(["-f", if quick { "ba[protocol^=m3u8]" } else { "bestaudio/best" }, "-x", "--audio-format", codec, "--audio-quality", "0"]);
    } else {
        let format = if quick { quick_format(&item.quality) } else { format_for(url, &item.quality) };
        c.args(["-f", &format, "--merge-output-format", "mp4"]);
    }
    c.arg("--").arg(url);
    c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("yt-dlp couldn't start: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let errors = Arc::new(Mutex::new(String::new()));
    let err_thread = {
        let errors = errors.clone();
        std::thread::spawn(move || {
            if let Some(e) = stderr {
                for line in BufReader::new(e).lines().map_while(Result::ok) {
                    if let Ok(mut s) = errors.lock() {
                        s.push_str(&line);
                        s.push('\n');
                    }
                }
            }
        })
    };
    let file: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let child = Arc::new(Mutex::new(child));
    // Stop kills yt-dlp and its ffmpeg; the parts stay, so Resume carries on.
    // Any output from yt-dlp counts as alive; joining and converting (no output) are given time.
    let alive = Arc::new(Mutex::new(Instant::now()));
    let busy_finishing = Arc::new(AtomicBool::new(false));
    let stalled = Arc::new(AtomicBool::new(false));
    {
        let child = child.clone();
        let stop = stop.clone();
        let (alive, busy_finishing, stalled) = (alive.clone(), busy_finishing.clone(), stalled.clone());
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let Ok(mut c) = child.lock() else { break };
                if matches!(c.try_wait(), Ok(Some(_))) {
                    break;
                }
                if stopped(&stop) {
                    kill_tree(&mut c);
                    break;
                }
                let quiet = alive.lock().map(|a| a.elapsed()).unwrap_or_default();
                if quiet > STALL_AFTER && !busy_finishing.load(std::sync::atomic::Ordering::SeqCst) {
                    stalled.store(true, std::sync::atomic::Ordering::SeqCst);
                    kill_tree(&mut c);
                    break;
                }
            }
        });
    }
    // Several streams (video, then audio) each count from zero: what finished is added up.
    let mut streams_done: u64 = 0;
    let mut last_format = String::new();
    let mut last_total: u64 = 0;
    let mut last_done: u64 = 0;
    let mut last_line = String::new();
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let progress_line = line.starts_with("MDP ");
            if let Ok(mut a) = alive.lock() {
                // A progress line counts only when bytes moved (yt-dlp repeats the last one).
                if !progress_line || line != last_line {
                    *a = Instant::now();
                }
            }
            if line.starts_with("[Merger]") || line.starts_with("[ExtractAudio]") || line.starts_with("[Fixup") || line.starts_with("[VideoConvertor]") {
                busy_finishing.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            last_line = line.clone();
            if let Some(rest) = line.strip_prefix("MDP ") {
                let f: Vec<&str> = rest.split(' ').collect();
                let num = |i: usize| f.get(i).and_then(|s| s.parse::<f64>().ok());
                let done = num(0).unwrap_or(0.0) as u64;
                let total = num(1).or(num(2)).map(|t| t as u64);
                let format = f.get(5).copied().unwrap_or("").to_string();
                if format != last_format && !last_format.is_empty() {
                    streams_done += last_total.max(last_done);
                }
                last_format = format;
                last_done = done;
                last_total = total.unwrap_or(0);
                let (fi, fc) = (num(3), num(4));
                set(live, |l| {
                    l.downloaded = streams_done + done;
                    l.total = total.map(|t| streams_done + t);
                    l.resumable = Some(true);
                    l.stage = match (fi, fc) {
                        (Some(i), Some(c)) if c > 1.0 => format!("Receiving data... (piece {} of {})", i as u64, c as u64),
                        _ => "Receiving data...".into(),
                    };
                    if l.parts.len() != 1 {
                        l.parts = vec![super::Part::default()];
                    }
                    if let Some(p) = l.parts.first_mut() {
                        p.start = 0;
                        p.end = l.total.unwrap_or(0);
                        p.done = l.downloaded;
                        p.active = true;
                        p.info = "Receiving data...".into();
                    }
                });
            } else if let Some(p) = line.strip_prefix("MDFILE ") {
                if let Ok(mut f) = file.lock() {
                    *f = Some(PathBuf::from(p.trim()));
                }
            } else if line.starts_with("[Merger]") {
                set(live, |l| l.stage = "Joining video and audio...".into());
            } else if line.starts_with("[ExtractAudio]") {
                set(live, |l| l.stage = "Converting audio...".into());
            } else if line.starts_with("[FixupM3u8]") || line.starts_with("[Fixup") {
                set(live, |l| l.stage = "Finishing the file...".into());
            } else if line.contains("has already been downloaded") {
                set(live, |l| l.stage = "Already downloaded".into());
            }
        }
    }
    let status = loop {
        if let Ok(mut c) = child.lock() {
            if let Ok(Some(s)) = c.try_wait() {
                break Some(s);
            }
        } else {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = err_thread.join();
    drop(temp);
    if stopped(stop) {
        return Err(super::STOPPED.into());
    }
    if stalled.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(STALLED.into());
    }
    let found = file.lock().ok().and_then(|f| f.clone());
    match (status.map(|s| s.success()), found) {
        (Some(true), Some(p)) if p.is_file() => Ok(p),
        (Some(true), _) if super::counts_addresses(url) => Err(super::REFUSED.into()),
        (Some(true), _) => Err("yt-dlp finished without a file".into()),
        _ => {
            let errors = errors.lock().map(|e| e.clone()).unwrap_or_default();
            // The site said "too many": next time fewer pieces go at once.
            if errors.contains("429") || errors.contains("Too Many Requests") {
                super::gate::refused_elsewhere(url, fragments as usize);
            }
            Err(clean_error(&errors))
        }
    }
}

/// End a program and what it started (yt-dlp's ffmpeg).
pub fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = command(std::path::Path::new("taskkill"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Two links on one site: `dash-s25-n50-nl-cdn.eporner.com` and `www.eporner.com`.
pub fn same_site(a: &str, b: &str) -> bool {
    let (x, y) = (super::proxy::site_of(a), super::proxy::site_of(b));
    x.contains('.') && x == y
}

/// Sites yt-dlp reads as pages (the link itself isn't a file).
pub fn is_video_page(url: &str) -> bool {
    let host = crate::settings::host_of(url);
    const SITES: &[&str] = &[
        "youtube.com", "youtu.be", "instagram.com", "facebook.com", "fb.watch", "tiktok.com", "twitter.com", "x.com",
        "vimeo.com", "dailymotion.com", "reddit.com", "twitch.tv", "soundcloud.com", "bilibili.com", "pinterest.com",
        "linkedin.com", "threads.net", "streamable.com", "rumble.com", "ok.ru", "vk.com", "bandcamp.com",
    ];
    SITES.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_short() {
        assert_eq!(
            clean_error("WARNING: x\nERROR: [instagram] C1x: Requested content is not available\n"),
            "Requested content is not available"
        );
    }

    #[test]
    fn cdn_and_page_are_one_site() {
        let cdn = "https://dash-s25-n50-nl-cdn.eporner.com/hls/v1/1-,720p-av1,.mp4.urlset/master.m3u8?hash=a";
        assert!(same_site(cdn, "https://www.eporner.com/video-abc/title/"));
        assert!(!same_site(cdn, "https://www.example.com/watch"));
        assert!(!same_site("https://a.co.uk/x", "https://b.co.uk/y"));
    }

    #[test]
    fn a_single_mp4_is_a_plain_file() {
        let one: serde_json::Value = serde_json::from_str(r#"{"url":"https://cdn/x.mp4","protocol":"https"}"#).unwrap();
        assert_eq!(plain_file_of(&one).as_deref(), Some("https://cdn/x.mp4"));
        let hls: serde_json::Value = serde_json::from_str(r#"{"url":"https://cdn/x.m3u8","protocol":"m3u8_native"}"#).unwrap();
        assert_eq!(plain_file_of(&hls), None);
        let pair: serde_json::Value = serde_json::from_str(r#"{"requested_formats":[{},{}],"protocol":"https+https"}"#).unwrap();
        assert_eq!(plain_file_of(&pair), None);
    }

    #[test]
    fn the_temporary_folder_stays_while_another_download_uses_it() {
        let folder = std::env::temp_dir().join(format!("md-temp-test-{}", std::process::id()));
        let item = Item { folder: folder.clone(), name: "a.mp4".into(), ..Default::default() };
        let temp = folder.join(".mdtemp");
        std::fs::create_dir_all(&temp).unwrap();
        let (one, two) = (TempDir::of(&item), TempDir::of(&item));
        remove_leftovers(&item);
        drop(one);
        assert!(temp.is_dir(), "the second download is still using it");
        drop(two);
        let gone = !temp.exists();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(gone);
    }

    #[test]
    fn timeouts_are_tried_again() {
        assert!(network_hiccup("Unable to download webpage: HTTPSConnectionPool(host='www.eporner.com', port=443): Read timed out."));
        assert!(!network_hiccup("HTTP Error 404: Not Found"));
        assert!(network_hiccup("Unable to download JSON metadata: ('Connection aborted.', RemoteDisconnected('Remote end closed connection without response'))"));
        assert!(page_hiccup("Failed to parse JSON (caused by JSONDecodeError(\"Expecting value in '<HTML>'\"))"));
        assert!(page_hiccup("Unable to download JSON metadata: HTTP Error 502: Bad Gateway"));
        assert!(!page_hiccup("HTTP Error 404: Not Found"));
    }

    #[test]
    fn a_refused_youtube_link_goes_the_other_way() {
        let mut gone = Vec::new();
        let r = by_routes(&[Route::Full, Route::Quick], |route| {
            gone.push(route);
            if route == Route::Full { Err("unable to download video data: HTTP Error 403: Forbidden".into()) } else { Ok(1) }
        });
        assert_eq!((r, gone), (Ok(1), vec![Route::Full, Route::Quick]));
        // Stopped, or the connection: no other way.
        for e in [super::super::STOPPED, STALLED, "Read timed out."] {
            let mut n = 0;
            let r: Result<(), String> = by_routes(&[Route::Full, Route::Quick], |_| {
                n += 1;
                Err(e.into())
            });
            assert_eq!((r, n), (Err(e.to_string()), 1));
        }
        // Both failed: the last way's reason is the one told.
        let r: Result<(), String> = by_routes(&[Route::Full, Route::Quick], |route| Err(format!("{route:?}")));
        assert_eq!(r, Err("Quick".into()));
    }

    #[test]
    fn a_stream_part_is_resumed_the_way_it_began() {
        let folder = std::env::temp_dir().join(format!("md-part-test-{}", std::process::id()));
        let item = Item { folder: folder.clone(), name: "a.mp4".into(), ..Default::default() };
        let temp = folder.join(".mdtemp");
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(temp.join("a.f398.mp4.part"), b"x").unwrap();
        let plain = stream_part_here(&item);
        std::fs::write(temp.join("a.f232.mp4.ytdl"), b"x").unwrap();
        let stream = stream_part_here(&item);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!((plain, stream), (false, true));
    }

    #[test]
    fn the_quick_way_takes_streams_only() {
        assert!(is_youtube("https://www.youtube.com/shorts/x") && is_youtube("https://youtu.be/x"));
        assert!(!is_youtube("https://notyoutube.com/x") && !is_youtube("https://a.com/?u=youtu.be"));
        assert_eq!(quick_format("720p"), "bv*[height<=720][protocol^=m3u8]+ba[protocol^=m3u8]");
        assert_eq!(quick_format("Best available"), "bv*[protocol^=m3u8]+ba[protocol^=m3u8]");
    }

    /// Against YouTube itself: `cargo test live_youtube -- --ignored --nocapture`, with
    /// MD_DATA_DIR at a folder for the tools, and MD_TEST_URLS (space between).
    #[test]
    #[ignore]
    fn live_youtube() {
        let folder = std::env::temp_dir().join(format!("md-live-{}", std::process::id()));
        let _ = tools::ytdlp(&|_| {}).unwrap();
        for url in std::env::var("MD_TEST_URLS").unwrap().split(' ') {
            let t = Instant::now();
            let info = analyze(&Item::default(), url).unwrap();
            println!("{url}: read in {:.1} s, {:?}", t.elapsed().as_secs_f32(), info.heights);
            for (mode, quality) in [("Video", "720p"), ("Video", "Best available"), ("Audio", "")] {
                let name = format!("{} {mode} {quality}", crate::util::clean_filename(&info.title, "v"));
                let item = Item { url: url.into(), folder: folder.clone(), name, mode: mode.into(), quality: quality.into(), ..Default::default() };
                let req = Request { item, connections: 8 };
                let t = Instant::now();
                let r = download(&req, &Default::default(), &Default::default());
                let size = r.as_ref().ok().and_then(|p| p.metadata().ok()).map(|m| m.len());
                println!("  {mode} {quality}: {:.1} s, {size:?} {r:?}", t.elapsed().as_secs_f32());
                assert!(r.is_ok());
            }
            // The second way too.
            let item = Item { url: url.into(), folder: folder.clone(), name: "quick".into(), quality: "720p".into(), ..Default::default() };
            let t = Instant::now();
            let r = download_by(&Request { item, connections: 8 }, url, Route::Quick, &Default::default(), &Default::default());
            println!("  second way: {:.1} s, {r:?}", t.elapsed().as_secs_f32());
            assert!(r.is_ok() && tools::deno_here().is_some());
        }
    }

    #[test]
    fn youtube_prefers_mp4() {
        assert!(format_for("https://www.youtube.com/watch?v=x", "720p").starts_with("bv*[height<=720][ext=mp4]"));
        assert!(format_for("https://vimeo.com/1", "Best available").starts_with("bv*+ba"));
    }
}
