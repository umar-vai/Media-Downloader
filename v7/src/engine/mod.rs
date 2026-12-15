//! Downloads run here, one thread each (and a thread per connection): a plain file in parts
//! (http.rs), an HLS stream in pieces (hls.rs), a video page through yt-dlp (ytdlp.rs).

pub mod hls;
pub mod http;
pub mod pair;
pub mod tools;
pub mod ytdlp;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::{Item, Kind};

/// A part of a file being downloaded: from `start` to `end` (exclusive), `done` bytes of it here.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub start: u64,
    pub end: u64,
    pub done: u64,
    /// A connection is downloading it now.
    pub active: bool,
    /// What its connection is doing ("Receiving data...", "Connecting...").
    pub info: String,
}

impl Part {
    pub fn left(&self) -> u64 {
        self.end.saturating_sub(self.start + self.done)
    }
}

/// Where a running download stands, read by the windows.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub downloaded: u64,
    pub total: Option<u64>,
    /// Bytes per second, smoothed.
    pub speed: f64,
    pub parts: Vec<Part>,
    /// "Receiving data...", "Merging video and audio...".
    pub stage: String,
    pub resumable: Option<bool>,
    /// The real file name, once the server or the site said it.
    pub real_name: Option<String>,
    /// How it ended: the file, or why not.
    pub finished: Option<Result<PathBuf, String>>,
    pub active_ms: u64,
}

pub struct Job {
    pub id: u64,
    pub live: Arc<Mutex<Live>>,
    pub stop: Arc<AtomicBool>,
}

impl Job {
    pub fn snapshot(&self) -> Live {
        self.live.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn done(&self) -> bool {
        self.live.lock().map(|l| l.finished.is_some()).unwrap_or(true)
    }
}

/// What a download thread needs (a copy of the item's fields).
#[derive(Clone)]
pub struct Request {
    pub item: Item,
    pub connections: u32,
}

/// Start a download in the background. `wake` repaints the windows as it runs.
pub fn start(req: Request, wake: impl Fn() + Send + Sync + 'static) -> Job {
    let live = Arc::new(Mutex::new(Live {
        downloaded: req.item.downloaded,
        total: req.item.size,
        stage: "Connecting...".into(),
        active_ms: req.item.active_ms,
        parts: req
            .item
            .parts
            .iter()
            .map(|&(start, end, done)| Part { start, end, done, ..Default::default() })
            .collect(),
        ..Default::default()
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(wake);
    let job = Job { id: req.item.id, live: live.clone(), stop: stop.clone() };

    // The sampler: speed, active time, a repaint four times a second.
    {
        let live = live.clone();
        let wake = wake.clone();
        std::thread::spawn(move || {
            let mut last = live.lock().map(|l| l.downloaded).unwrap_or(0);
            let mut at = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let Ok(mut l) = live.lock() else { break };
                let dt = at.elapsed().as_secs_f64();
                at = Instant::now();
                let got = l.downloaded.saturating_sub(last) as f64;
                last = l.downloaded;
                let now_rate = got / dt.max(0.001);
                l.speed = if l.speed <= 0.0 { now_rate } else { l.speed * 0.75 + now_rate * 0.25 };
                if got > 0.0 {
                    l.active_ms += (dt * 1000.0) as u64;
                }
                let over = l.finished.is_some();
                drop(l);
                wake();
                if over {
                    break;
                }
            }
        });
    }

    std::thread::spawn(move || {
        let result = match req.item.kind {
            Kind::File => http::download(&req, &live, &stop),
            Kind::Hls => match hls::download(&req, &live, &stop) {
                Err(e) if e.starts_with(hls::USE_YTDLP) && !stop.load(Ordering::SeqCst) => {
                    ytdlp::download(&req, &live, &stop)
                }
                other => other,
            },
            Kind::Video => ytdlp::download(&req, &live, &stop),
            Kind::Pair => pair::download(&req, &live, &stop),
        };
        let result = if stop.load(Ordering::SeqCst) && result.is_err() {
            Err(STOPPED.to_string())
        } else {
            result
        };
        if let Err(e) = &result {
            if e != STOPPED {
                crate::util::log(&format!("download {} failed: {e}", req.item.url));
            }
        }
        if let Ok(mut l) = live.lock() {
            if let Ok(p) = &result {
                if let Ok(meta) = std::fs::metadata(p) {
                    l.downloaded = meta.len();
                    l.total = Some(meta.len());
                }
            }
            l.finished = Some(result);
        }
        wake();
    });
    job
}

pub const STOPPED: &str = "Stopped";

pub fn stopped(stop: &AtomicBool) -> bool {
    stop.load(Ordering::SeqCst)
}

/// The request's headers as a list: the browser's own, its Referer, its cookies for `url`.
pub fn headers_for(item: &Item, url: &str) -> Vec<(String, String)> {
    let mut h: Vec<(String, String)> = Vec::new();
    let mut ua = false;
    for (k, v) in &item.headers {
        if k.eq_ignore_ascii_case("user-agent") {
            ua = true;
        }
        if ["user-agent", "origin", "accept-language", "accept"].iter().any(|x| k.eq_ignore_ascii_case(x)) {
            h.push((k.clone(), v.clone()));
        }
    }
    if !ua {
        h.push(("User-Agent".into(), BROWSER_UA.into()));
    }
    let referer = if !item.referer.is_empty() { &item.referer } else { &item.page_url };
    if referer.starts_with("http") {
        h.push(("Referer".into(), referer.clone()));
    }
    if !item.cookie_file.is_empty() {
        if let Some(c) = cookie_header(std::path::Path::new(&item.cookie_file), url) {
            h.push(("Cookie".into(), c));
        }
    }
    h
}

pub const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// The cookies of a Netscape cookie file that go with `url`.
pub fn cookie_header(file: &std::path::Path, url: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?.to_lowercase();
    let path = u.path();
    let secure = u.scheme() == "https";
    let mut pairs = Vec::new();
    for line in text.lines() {
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 {
            continue;
        }
        let domain = f[0].trim_start_matches('.').to_lowercase();
        let host_ok = host == domain || (f[1] == "TRUE" && host.ends_with(&format!(".{domain}")));
        if host_ok && path.starts_with(f[2]) && (f[3] != "TRUE" || secure) {
            pairs.push(format!("{}={}", f[5], f[6]));
        }
    }
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

/// The browser's cookies (chrome.cookies objects) as a Netscape cookie file; its path.
pub fn write_cookie_file(cookies: &[serde_json::Value]) -> Option<PathBuf> {
    let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
    for c in cookies.iter().take(2000) {
        let s = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let (mut domain, name, value) = (s("domain"), s("name"), s("value"));
        if domain.is_empty() || name.is_empty() || format!("{domain}{name}{value}").contains(['\r', '\n', '\t']) {
            continue;
        }
        let host_only = c.get("hostOnly").and_then(|v| v.as_bool()).unwrap_or(false);
        if !host_only && !domain.starts_with('.') {
            domain = format!(".{domain}");
        }
        let path = Some(s("path")).filter(|p| !p.is_empty()).unwrap_or_else(|| "/".into());
        let secure = c.get("secure").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut expires = c.get("expirationDate").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
        if expires <= 0 {
            expires = crate::util::now() + 7 * 24 * 3600;
        }
        let prefix = if c.get("httpOnly").and_then(|v| v.as_bool()).unwrap_or(false) { "#HttpOnly_" } else { "" };
        lines.push(format!(
            "{prefix}{domain}\t{}\t{path}\t{}\t{expires}\t{name}\t{value}",
            if host_only { "FALSE" } else { "TRUE" },
            if secure { "TRUE" } else { "FALSE" }
        ));
    }
    if lines.len() == 1 {
        return None;
    }
    let dir = crate::paths::cookies_dir();
    // Old ones go after a week.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(7 * 24 * 3600));
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = dir.join(format!("{}.txt", crate::util::random_hex(8)));
    std::fs::write(&file, lines.join("\n") + "\n").ok()?;
    Some(file)
}
