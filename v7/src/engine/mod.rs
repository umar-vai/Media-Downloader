//! Downloads run here, one thread each (and a thread per connection): a plain file in parts
//! (http.rs), an HLS stream in pieces (hls.rs), a video page through yt-dlp (ytdlp.rs).

pub mod gate;
pub mod hls;
pub mod http;
pub mod pair;
pub mod tools;
pub mod proxy;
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
    /// While the pieces are joined into the file (after the download): how far, 0 to 1.
    pub join: Option<f32>,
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
            // The stream's many pieces use its link up at such a site (it then hangs); the page
            // has the same video as one file.
            Kind::Hls if counts_addresses(&page_of(&req.item)) => {
                let mut page = req.clone();
                page.item.url = page_of(&req.item);
                page.item.fallback_url.clear();
                // An older version's pieces of the stream: of no use now.
                let _ = std::fs::remove_dir_all(req.item.folder.join(format!(".{}.mdhls", req.item.id)));
                from_page(&page, &live, &stop)
            }
            Kind::Hls => match hls::download(&req, &live, &stop) {
                Err(e) if e.starts_with(hls::USE_YTDLP) && !stop.load(Ordering::SeqCst) => {
                    ytdlp::download(&req, &live, &stop)
                }
                // The captured stream could not be read (expired, or the CDN refused it): the
                // page it came from, read afresh by yt-dlp.
                // A network that kept failing or a busy site is not: the download stops and
                // starts again later by itself from the pieces already here.
                Err(e) if e != STOPPED && hls::needs_page(&e) && !page_of(&req.item).is_empty() && !stop.load(Ordering::SeqCst) => {
                    crate::util::log(&format!("download {} failed: {e}; trying the page", req.item.url));
                    let mut page = req.clone();
                    page.item.url = page_of(&req.item);
                    page.item.fallback_url.clear();
                    from_page(&page, &live, &stop)
                }
                other => other,
            },
            Kind::Video if counts_addresses(&req.item.url) => from_page(&req, &live, &stop),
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

/// Sites that stop a video's link once it was asked for from several addresses (a proxy or a
/// provider that sends each connection out by another one).
pub fn counts_addresses(url: &str) -> bool {
    proxy::site_of(url) == "eporner.com"
}

/// Connections at once to such a site: one link was seen to last for five to seven addresses.
pub const FEW: u32 = 3;

/// Such a site refused one fresh link after another ("kept refusing": tried again later).
pub const REFUSED: &str = "The site kept refusing the video's links";

fn start_over(live: &Arc<Mutex<Live>>) {
    if let Ok(mut l) = live.lock() {
        l.parts.clear();
        l.downloaded = 0;
        l.total = None;
    }
}

/// Download a plain file whose links stop working on the way: each time one does, a fresh link
/// goes on from the parts already here. None when the page has no plain file (yt-dlp's work).
fn with_fresh_links(
    mut req: Request,
    live: &Arc<Mutex<Live>>,
    stop: &Arc<AtomicBool>,
    mut link: impl FnMut() -> Result<Option<String>, String>,
) -> Option<Result<PathBuf, String>> {
    let got = || live.lock().map(|l| l.downloaded).unwrap_or(0);
    let rest = |idle: u64| {
        let until = Instant::now() + Duration::from_millis(idle * if cfg!(test) { 20 } else { 2000 });
        while Instant::now() < until && !stopped(stop) {
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let mut idle = 0;
    loop {
        if stopped(stop) {
            return Some(Err(STOPPED.into()));
        }
        match link() {
            Ok(Some(l)) => req.item.url = l,
            Ok(None) => return None,
            // What is here already is worth asking a few more times for.
            Err(e) if got() > 0 && idle < 4 && !stopped(stop) => {
                crate::util::log(&format!("{}: no fresh link ({e})", req.item.name));
                idle += 1;
                rest(idle);
                continue;
            }
            Err(e) => return Some(Err(e)),
        }
        let before = got();
        let e = match http::download(&req, live, stop) {
            Ok(p) => return Some(Ok(p)),
            Err(e) => e,
        };
        let disk = e.starts_with("Can't ") || e.starts_with("Not enough room");
        if e == STOPPED || stopped(stop) || disk {
            return Some(Err(e));
        }
        crate::util::log(&format!("{} stopped at {} bytes ({e}): a fresh link", req.item.name, got()));
        // A link that brought nothing: fewer connections, and not for ever.
        idle = if got() > before { 0 } else { idle + 1 };
        if idle >= 5 {
            return Some(Err(format!("{REFUSED} ({e})")));
        }
        if idle > 0 {
            req.connections = 1;
        }
        if let Ok(mut l) = live.lock() {
            // The same file, by another link: its parts go on.
            req.item.size = l.total;
            for p in &mut l.parts {
                p.active = false;
            }
            l.stage = "The site stopped the link: getting a fresh one...".into();
        }
        rest(idle);
    }
}

/// A video from its page, with fresh links: a plain MP4 (Eporner) is fetched by the app's own
/// engine over many connections, at full speed; anything else, or when that fails, by yt-dlp.
fn from_page(page: &Request, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    if let Ok(mut l) = live.lock() {
        l.stage = "Getting fresh links from the page...".into();
    }
    if page.item.mode != "Audio" {
        if counts_addresses(&page.item.url) {
            let mut left = page.clone();
            left.connections = page.connections.clamp(1, FEW);
            // Parts without their file are an older version's stream pieces, not this file's.
            if !http::part_path(&page.item.path()).is_file() {
                start_over(live);
            }
            let r = with_fresh_links(left, live, stop, || ytdlp::direct_link(&page.item, &page.item.url, stop));
            if let Some(r) = r {
                return r;
            }
        } else if let Ok(Some(link)) = ytdlp::direct_link(&page.item, &page.item.url, stop) {
            let mut file = page.clone();
            file.item.url = link;
            // The pieces counted so far were the stream's: this is a new file.
            start_over(live);
            match http::download(&file, live, stop) {
                Err(e) if e != STOPPED && !stop.load(Ordering::SeqCst) => {
                    crate::util::log(&format!("download {} failed: {e}; yt-dlp reads the page", file.item.url));
                }
                other => return other,
            }
        }
    }
    if let Ok(mut l) = live.lock() {
        l.stage = "Trying the page instead...".into();
        l.parts.clear();
        l.downloaded = 0;
    }
    ytdlp::download(page, live, stop)
}

/// The page to download a captured stream from when the stream fails: the one given when it
/// was added, else (a download added by an older version) the page it was caught on, when the
/// stream comes from that site's own servers.
fn page_of(item: &crate::model::Item) -> String {
    if !item.fallback_url.is_empty() {
        return item.fallback_url.clone();
    }
    let page = &item.page_url;
    if page.starts_with("http") && *page != item.url && ytdlp::same_site(&item.url, page) {
        return page.clone();
    }
    String::new()
}

/// Show how far joining has got: the bar from 0 to 100 % again, and "`label` 45%".
pub fn set_join(live: &Arc<Mutex<Live>>, label: &str, frac: f32) {
    let frac = frac.clamp(0.0, 1.0);
    if let Ok(mut l) = live.lock() {
        l.join = Some(frac);
        l.stage = format!("{label} {:.0}%", frac * 100.0);
    }
}

/// Run ffmpeg joining files into `out` while the progress window shows how far it got
/// (`out`'s size against `expected`, the size of what goes in), as `from`..`to` of the
/// joining bar. With `faststart` ffmpeg then moves the file's index to its front, which takes
/// about as long again with no growth to see: that part is reckoned by time.
#[allow(clippy::too_many_arguments)]
pub fn run_joining(
    mut c: std::process::Command,
    out: &std::path::Path,
    expected: u64,
    faststart: bool,
    live: &Arc<Mutex<Live>>,
    label: &str,
    (from, to): (f32, f32),
    stop: &AtomicBool,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("ffmpeg couldn't start: {e}"))?;
    let err = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(mut e) = err {
            let _ = std::io::Read::read_to_end(&mut e, &mut v);
        }
        v
    });
    let start = Instant::now();
    let (mut last_size, mut still, mut written_in): (u64, u32, Option<Duration>) = (0, 0, None);
    let status = loop {
        if let Ok(Some(st)) = child.try_wait() {
            break st;
        }
        if stopped(stop) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(out);
            return Err(STOPPED.into());
        }
        let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
        let written = (size as f64 / expected.max(1) as f64).min(1.0) as f32;
        // Writing is over once the file stops growing for a moment.
        if size > 0 && size == last_size {
            still += 1;
            if still >= 3 && written_in.is_none() && faststart && written > 0.5 {
                written_in = Some(start.elapsed());
            }
        } else {
            still = 0;
        }
        last_size = size;
        let frac = match (faststart, written_in) {
            (false, _) => written * 0.99,
            (true, None) => written * 0.6,
            (true, Some(w)) => 0.6 + 0.39 * ((start.elapsed() - w).as_secs_f32() / w.as_secs_f32().max(0.5)).min(1.0),
        };
        set_join(live, label, from + (to - from) * frac);
        std::thread::sleep(Duration::from_millis(150));
    };
    let stderr = reader.join().unwrap_or_default();
    if status.success() {
        set_join(live, label, to);
    }
    Ok(std::process::Output { status, stdout: Vec::new(), stderr })
}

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
    // (path length, domain length, name, value) of every cookie that goes with the url.
    let mut found: Vec<(usize, usize, &str, &str)> = Vec::new();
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
            found.push((f[2].len(), domain.len(), f[5], f[6]));
        }
    }
    // Each name once, the most specific first (longest path, then the closest domain), as a
    // browser sends them. A name sent twice makes Google answer with its sign-in page
    // (accounts.google.com/CookieMismatch) instead of the file.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut seen = std::collections::HashSet::new();
    let pairs: Vec<String> = found
        .into_iter()
        .filter(|(_, _, name, _)| seen.insert(*name))
        .map(|(_, _, name, value)| format!("{name}={value}"))
        .collect();
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

/// The browser's cookies (chrome.cookies objects) as a Netscape cookie file; its path.
pub fn write_cookie_file(cookies: &[serde_json::Value]) -> Option<PathBuf> {
    let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
    // The extension asks for the cookies of the link, the referer and the page, so the same
    // cookie (a .google.com one, say) can come more than once: keep it once.
    let mut seen = std::collections::HashSet::new();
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
        if !seen.insert((domain.to_lowercase(), path.clone(), name.clone())) {
            continue;
        }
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

#[cfg(test)]
mod cookie_tests {
    use super::*;

    /// A cookie that came twice goes once; of two with one name, the closest domain wins.
    #[test]
    fn each_cookie_once() {
        let dir = std::env::temp_dir().join(format!("md-cookie-test-{}", crate::util::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("c.txt");
        std::fs::write(
            &file,
            "# Netscape HTTP Cookie File\n\
             #HttpOnly_.google.com\tTRUE\t/\tTRUE\t0\tSID\ta\n\
             #HttpOnly_.google.com\tTRUE\t/\tTRUE\t0\tSID\ta\n\
             .google.com\tTRUE\t/\tTRUE\t0\tOSID\twide\n\
             drive.usercontent.google.com\tFALSE\t/\tTRUE\t0\tOSID\tnear\n\
             drive.google.com\tFALSE\t/\tTRUE\t0\tOTHER\tx\n",
        )
        .unwrap();
        let h = cookie_header(&file, "https://drive.usercontent.google.com/download?id=1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut got: Vec<&str> = h.split("; ").collect();
        got.sort();
        assert_eq!(got, vec!["OSID=near", "SID=a"]);
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;

    /// ffmpeg's joining shows on the bar, rising to 100 % (skipped without ffmpeg on PATH).
    #[test]
    fn joining_shows_how_far_it_got() {
        let Some(ffmpeg) = std::env::var_os("PATH").and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("ffmpeg.exe"))
                .find(|f| f.is_file())
        }) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("md-join-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.mp4");
        let made = tools::command(&ffmpeg)
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1280x720:rate=30",
                "-t",
                "20",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-qp",
                "0",
            ])
            .arg(&src)
            .status()
            .unwrap();
        assert!(made.success());
        let out = dir.join("out.mp4");
        let mut c = tools::command(&ffmpeg);
        c.args(["-y", "-v", "error", "-i"])
            .arg(&src)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&out);
        let live = Arc::new(Mutex::new(Live::default()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (l2, s2) = (live.clone(), seen.clone());
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        let watcher = std::thread::spawn(move || {
            while !d2.load(Ordering::Relaxed) {
                if let Some(j) = l2.lock().unwrap().join {
                    s2.lock().unwrap().push(j);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let size = std::fs::metadata(&src).unwrap().len();
        let o = run_joining(
            c,
            &out,
            size,
            true,
            &live,
            "Joining...",
            (0.0, 1.0),
            &AtomicBool::new(false),
        )
        .unwrap();
        done.store(true, Ordering::Relaxed);
        watcher.join().unwrap();
        assert!(o.status.success());
        let l = live.lock().unwrap();
        assert_eq!(l.join, Some(1.0));
        assert_eq!(l.stage, "Joining... 100%");
        let seen = seen.lock().unwrap();
        assert!(
            seen.windows(2).all(|w| w[0] <= w[1]),
            "never goes back: {seen:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::AtomicUsize;

    const BIG: usize = 9_000_000;
    fn byte(at: usize) -> u8 {
        (at / 7 % 251) as u8
    }

    /// Eporner's way: a link (`/1.mp4`, `/2.mp4`...) serves `lasts` requests, each of at most
    /// 1.5 MB, then sends everyone to a short stand-in video.
    fn site(lasts: usize) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let used: Arc<Mutex<std::collections::HashMap<String, usize>>> = Default::default();
        std::thread::spawn(move || {
            for c in listener.incoming().flatten() {
                let used = used.clone();
                std::thread::spawn(move || {
                    let mut c = c;
                    let (mut req, mut b) = (Vec::new(), [0u8; 1]);
                    while !req.ends_with(b"\r\n\r\n") && c.read(&mut b).unwrap_or(0) == 1 {
                        req.push(b[0]);
                    }
                    let req = String::from_utf8_lossy(&req).to_string();
                    let path = req.split(' ').nth(1).unwrap_or("").to_string();
                    let range = req.lines().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(String::from)).unwrap_or("0-".into());
                    let (from, to) = range.split_once('-').unwrap();
                    let from: usize = from.parse().unwrap();
                    let size = if path == "/na.mp4" { 642_497 } else { BIG };
                    if path != "/na.mp4" {
                        let mut u = used.lock().unwrap();
                        let n = u.entry(path).or_default();
                        *n += 1;
                        if *n > lasts {
                            let _ = write!(c, "HTTP/1.1 302 Found\r\nLocation: /na.mp4\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                            return;
                        }
                    }
                    if from >= size {
                        let _ = write!(c, "HTTP/1.1 416 No\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let end = to.parse::<usize>().unwrap_or(size - 1).min(size - 1);
                    let _ = write!(c, "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes {from}-{end}/{size}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", end + 1 - from);
                    let body: Vec<u8> = (from..=end.min(from + 1_500_000)).map(|i| if size == BIG { byte(i) } else { 0xEE }).collect();
                    let _ = c.write_all(&body);
                });
            }
        });
        port
    }

    fn run(lasts: usize, name: &str) -> (Result<PathBuf, String>, usize, PathBuf) {
        let port = site(lasts);
        let dir = std::env::temp_dir().join(format!("md-links-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let item = Item { name: "v.mp4".into(), folder: dir.clone(), kind: Kind::Video, ..Default::default() };
        let live = Arc::new(Mutex::new(Live::default()));
        let links = AtomicUsize::new(0);
        let r = with_fresh_links(Request { item, connections: 3 }, &live, &Arc::new(AtomicBool::new(false)), || {
            Ok(Some(format!("http://127.0.0.1:{port}/{}.mp4", links.fetch_add(1, Ordering::SeqCst) + 1)))
        });
        (r.unwrap(), links.load(Ordering::SeqCst), dir)
    }

    #[test]
    fn a_link_that_dies_is_followed_by_a_fresh_one_from_the_same_place() {
        let (r, links, dir) = run(4, "die");
        let data = std::fs::read(r.unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(links > 1);
        assert_eq!(data.len(), BIG);
        assert!(data.iter().enumerate().all(|(i, b)| *b == byte(i)), "every byte is the video's own");
    }

    #[test]
    fn a_page_that_fails_midway_does_not_lose_what_is_here() {
        let port = site(4);
        let dir = std::env::temp_dir().join(format!("md-links-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let item = Item { name: "v.mp4".into(), folder: dir.clone(), kind: Kind::Video, ..Default::default() };
        let live = Arc::new(Mutex::new(Live::default()));
        let mut n = 0;
        let r = with_fresh_links(Request { item, connections: 3 }, &live, &Arc::new(AtomicBool::new(false)), || {
            n += 1;
            if n == 2 { Err("Failed to parse JSON".into()) } else { Ok(Some(format!("http://127.0.0.1:{port}/{n}.mp4"))) }
        });
        let size = std::fs::metadata(r.unwrap().unwrap()).unwrap().len();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(size, BIG as u64);
    }

    #[test]
    fn the_not_available_video_is_never_saved_as_the_video() {
        let (r, links, dir) = run(0, "dead");
        let saved = dir.join("v.mp4").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.unwrap_err().starts_with(REFUSED));
        assert_eq!(links, 5);
        assert!(!saved);
    }
}
