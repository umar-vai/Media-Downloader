//! A plain file, downloaded as IDM does: the file is split into parts, each fetched by its own
//! connection; a connection that finishes takes half of the biggest part still running
//! (dynamic segmentation), so every connection stays busy to the end. Parts are kept in the
//! list, so Stop and Resume (even after a restart) carry on where they were.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Live, Part, Request, headers_for, stopped};

/// A part smaller than this is not split again.
const MIN_SPLIT: u64 = 512 * 1024;
const CHUNK: usize = 64 * 1024;

/// A connection for links in general, through Windows' proxy when one is set (see proxy.rs).
pub fn agent() -> ureq::Agent {
    build_agent(super::proxy::any(), READ_WAIT)
}

/// A connection for `url`: through Windows' proxy, as the browser goes, unless the proxy's
/// list of exceptions sends that site direct.
pub fn agent_for(url: &str) -> ureq::Agent {
    build_agent(super::proxy::for_url(url), READ_WAIT)
}

/// How long a connection may go without a byte before it counts as dropped.
const READ_WAIT: Duration = Duration::from_secs(40);

/// A connection for the small pieces of a stream (`url`'s site): one that goes quiet is given
/// up sooner, so the piece is asked again on a fresh connection instead of hanging.
pub fn agent_for_pieces(url: &str) -> ureq::Agent {
    build_agent(super::proxy::for_url(url), Duration::from_secs(20))
}

fn build_agent(proxy: Option<String>, read_wait: Duration) -> ureq::Agent {
    let tls = native_tls::TlsConnector::new().map(Arc::new);
    let mut b = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(read_wait)
        // Each of a download's connections is used again for its next piece (ureq keeps one
        // per host otherwise, and the rest connect afresh for every piece).
        .max_idle_connections_per_host(16)
        .redirects(10);
    if let Ok(tls) = tls {
        b = b.tls_connector(tls);
    }
    if let Some(p) = proxy.and_then(|p| ureq::Proxy::new(p).ok()) {
        b = b.proxy(p);
    }
    b.build()
}

fn get(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    range: Option<(u64, Option<u64>)>,
) -> Result<ureq::Response, String> {
    let mut r = agent.get(url);
    for (k, v) in headers {
        r = r.set(k, v);
    }
    if let Some((from, to)) = range {
        let to = to.map(|t| t.to_string()).unwrap_or_default();
        r = r.set("Range", &format!("bytes={from}-{to}"));
    }
    match r.call() {
        Ok(resp) if stand_in(url, resp.get_url()) => Err(LINK_DEAD.into()),
        // The stand-in is short: a place far into the real video is past its end.
        Err(ureq::Error::Status(_, resp)) if stand_in(url, resp.get_url()) => Err(LINK_DEAD.into()),
        Ok(resp) => Ok(resp),
        Err(ureq::Error::Status(code, resp)) => Err(http_error(code, resp.header("Retry-After"))),
        Err(e) => Err(net_error(&e)),
    }
}

/// The site no longer takes this link; a fresh one from the page goes on where it stopped.
pub const LINK_DEAD: &str = "The site stopped this link";

/// Eporner answers a link it no longer takes with a short "not available" video (`/na.mp4`),
/// not an error: saved as it is, it would pass for the video.
fn stand_in(asked: &str, got: &str) -> bool {
    let last = |u: &str| u.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_lowercase();
    last(got) == "na.mp4" && last(asked) != "na.mp4"
}

fn http_error(code: u16, retry_after: Option<&str>) -> String {
    let what = match code {
        401 | 403 => "The server refused the download (it may need you to sign in, or the link expired)",
        404 | 410 => "The file is no longer on the server (404)",
        416 => "The server can't resume this file",
        429 => "The server says there were too many requests",
        500..=599 => "The server had a problem",
        _ => "The server answered with an error",
    };
    match retry_after.and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(s) => format!("{what} (HTTP {code}, retry after {s}s)"),
        None => format!("{what} (HTTP {code})"),
    }
}

/// The site said "too many requests" (429) or "busy" (503): see `http_error`.
fn busy(e: &str) -> bool {
    e.contains("(HTTP 429") || e.contains("(HTTP 503")
}

/// The site's own wait in a busy answer ("retry after 30s"), in seconds.
fn busy_wait(e: &str) -> Option<u64> {
    let rest = &e[e.find("retry after ")? + "retry after ".len()..];
    rest.split('s').next()?.parse().ok()
}

fn net_error(e: &ureq::Error) -> String {
    let s = e.to_string();
    if s.contains("dns") || s.contains("resolve") {
        "The server's address could not be found (check your connection)".into()
    } else if s.contains("timed out") || s.contains("Timeout") {
        "The connection timed out".into()
    } else {
        format!("Connection failed: {s}")
    }
}

/// What the server says about a file before it is downloaded.
pub struct Probe {
    pub total: Option<u64>,
    pub resumable: bool,
    pub name: Option<String>,
    pub content_type: String,
    pub final_url: String,
}

fn probe_of(resp: &ureq::Response) -> Probe {
    let status = resp.status();
    let total = if status == 206 {
        resp.header("Content-Range")
            .and_then(|cr| cr.rsplit('/').next())
            .and_then(|t| t.trim().parse().ok())
    } else {
        resp.header("Content-Length").and_then(|l| l.trim().parse().ok())
    };
    let resumable = status == 206 && total.is_some();
    Probe {
        total,
        resumable,
        name: resp.header("Content-Disposition").and_then(disposition_name),
        content_type: resp.header("Content-Type").unwrap_or("").to_lowercase(),
        final_url: resp.get_url().to_string(),
    }
}

/// Ask the server for the file's own name and size (the "Download file info" window, while
/// it is open).
pub fn probe(url: &str, item: &crate::model::Item) -> Result<Probe, String> {
    let agent = agent_for(url);
    let resp = get(&agent, url, &headers_for(item, url), Some((0, None)))?;
    let mut p = probe_of(&resp);
    if p.name.is_none() {
        let n = crate::util::name_from_url(&p.final_url);
        if !n.is_empty() {
            p.name = Some(n);
        }
    }
    Ok(p)
}

/// The name in a Content-Disposition header (filename* first).
pub fn disposition_name(cd: &str) -> Option<String> {
    let mut plain = None;
    for part in cd.split(';') {
        let part = part.trim();
        let lower = part.to_lowercase();
        if let Some(v) = lower.strip_prefix("filename*=").map(|_| &part[10..]) {
            let v = v.trim_matches('"');
            let v = v.splitn(3, '\'').last().unwrap_or(v);
            let n = crate::util::clean_filename(&crate::util::percent_decode(v), "");
            if !n.is_empty() {
                return Some(n);
            }
        } else if lower.starts_with("filename=") {
            let v = part[9..].trim().trim_matches('"');
            // Many servers send UTF-8 bytes as Latin-1: read them back as UTF-8.
            let bytes: Vec<u8> = v.chars().map(|c| c as u32).filter(|&c| c < 256).map(|c| c as u8).collect();
            let v = if v.chars().all(|c| (c as u32) < 256) {
                String::from_utf8(bytes).unwrap_or_else(|_| v.to_string())
            } else {
                v.to_string()
            };
            let n = crate::util::clean_filename(&crate::util::percent_decode(&v), "");
            if !n.is_empty() {
                plain = Some(n);
            }
        }
    }
    plain
}

pub fn part_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".mdpart");
    PathBuf::from(s)
}

pub fn download(req: &Request, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    let item = &req.item;
    let agent = agent_for(&item.url);
    let headers = headers_for(item, &item.url);
    let set = |f: &dyn Fn(&mut Live)| {
        if let Ok(mut l) = live.lock() {
            f(&mut l);
        }
    };

    // The parts already here (a resumed download).
    let saved: Vec<Part> = live.lock().map(|l| l.parts.clone()).unwrap_or_default();
    let resume_from = saved.iter().map(|p| p.done).sum::<u64>();

    // Ask for the first missing byte: the answer says the size and whether it can resume.
    let first_missing = saved.iter().find(|p| p.left() > 0).map(|p| p.start + p.done).unwrap_or(0);
    let mut tries = 0;
    let mut patience = super::gate::Patience::default();
    let resp = loop {
        // Every download from this site shares its pace (see gate.rs).
        let Some(turn) = super::gate::wait_turn(&item.url, stop) else {
            return Err(super::STOPPED.into());
        };
        match get(&agent, &item.url, &headers, Some((first_missing, None))) {
            Ok(r) => {
                turn.ok();
                break r;
            }
            Err(e) if busy(&e) => {
                turn.refused(busy_wait(&e));
                if !patience.keep_trying(&item.url) {
                    return Err(e);
                }
                set(&|l| l.stage = format!("{e}. Waiting for the site..."));
            }
            Err(e) if tries < 4 && !e.contains("(HTTP 4") && e != LINK_DEAD => {
                tries += 1;
                set(&|l| l.stage = format!("{e}. Trying again ({tries})..."));
                std::thread::sleep(Duration::from_secs(2 * tries));
            }
            Err(e) if e.contains("HTTP 416") && first_missing > 0 => {
                // Nothing left to get: the file is whole already.
                break get(&agent, &item.url, &headers, None)?;
            }
            Err(e) => return Err(e),
        }
    };
    let probe = probe_of(&resp);
    if probe.content_type.starts_with("text/html") {
        let ext = crate::util::ext_of(&item.name);
        if ext != ".html" && ext != ".htm" && probe.total.is_none_or(|t| t < 2_000_000) {
            return Err("The server sent a web page instead of the file (the link may have expired)".into());
        }
    }
    set(&|l| {
        l.total = probe.total;
        l.resumable = Some(probe.resumable);
        if let Some(n) = &probe.name {
            l.real_name = Some(n.clone());
        }
    });

    let target = item.path();
    let tmp = part_path(&target);
    let total = probe.total;

    // Saved parts only fit a file of the same size that is still on disk.
    let parts_ok = resume_from > 0
        && probe.resumable
        && total == item.size
        && tmp.is_file()
        && !saved.is_empty();
    if !probe.resumable || total.is_none() {
        // One connection from the start (the server can't send parts).
        set(&|l| {
            l.parts = vec![Part { start: 0, end: total.unwrap_or(0), done: 0, active: true, info: "Receiving data...".into() }];
            l.downloaded = 0;
            l.stage = "Receiving data...".into();
        });
        let mut resp = resp;
        if first_missing > 0 {
            resp = get(&agent, &item.url, &headers, None)?;
        }
        let mut file = File::create(&tmp).map_err(|e| format!("Can't write the file: {e}"))?;
        single(resp, &mut file, live, stop)?;
        drop(file);
        return finish(&tmp, &target);
    }
    let total = total.unwrap_or(0);

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&tmp)
        .map_err(|e| format!("Can't write the file: {e}"))?;
    // Sparse first: else Windows fills the whole file with zeros up to where a part writes
    // (gigabytes, on a slow disk), and every connection waits on it at a few bytes a second.
    make_sparse(&file);
    if file.metadata().map(|m| m.len()).unwrap_or(0) != total {
        file.set_len(total).map_err(|e| format!("Not enough room on the disk: {e}"))?;
    }
    let file = Arc::new(file);

    let parts: Vec<Part> = if parts_ok {
        saved.into_iter().map(|mut p| {
            p.active = false;
            p.info.clear();
            p
        }).collect()
    } else {
        vec![Part { start: 0, end: total, done: 0, active: false, info: String::new() }]
    };
    set(&|l| {
        l.parts = parts.clone();
        l.downloaded = parts.iter().map(|p| p.done).sum();
        l.stage = "Receiving data...".into();
    });

    // The first answer becomes the connection of the part it starts in.
    let first = Some((first_missing, resp));
    let first = Arc::new(Mutex::new(first));
    let failures = Arc::new(Mutex::new(Vec::<String>::new()));
    let conns = req.connections.clamp(1, 16) as usize;
    let mut threads = Vec::new();
    for n in 0..conns {
        let (live, stop, file, first, failures, agent, headers, url) = (
            live.clone(),
            stop.clone(),
            file.clone(),
            first.clone(),
            failures.clone(),
            agent.clone(),
            headers.clone(),
            item.url.clone(),
        );
        threads.push(std::thread::spawn(move || {
            // Connections start a little apart, as IDM's do.
            std::thread::sleep(Duration::from_millis(150 * n as u64));
            if let Err(e) = connection(&agent, &url, &headers, &file, &live, &stop, &first) {
                if let Ok(mut f) = failures.lock() {
                    f.push(e);
                }
            }
        }));
    }
    for t in threads {
        let _ = t.join();
    }
    if stopped(stop) {
        return Err(super::STOPPED.into());
    }
    let left: u64 = live.lock().map(|l| l.parts.iter().map(Part::left).sum()).unwrap_or(1);
    if left > 0 {
        let why = failures.lock().ok().and_then(|f| f.last().cloned()).unwrap_or_else(|| "The download stopped".into());
        return Err(why);
    }
    let _ = file.sync_all();
    drop(file);
    finish(&tmp, &target)
}

fn finish(tmp: &Path, target: &Path) -> Result<PathBuf, String> {
    if target.exists() {
        let _ = std::fs::remove_file(target);
    }
    std::fs::rename(tmp, target).map_err(|e| format!("Can't name the finished file: {e}"))?;
    Ok(target.to_path_buf())
}

fn single(mut resp: ureq::Response, file: &mut File, live: &Arc<Mutex<Live>>, stop: &AtomicBool) -> Result<(), String> {
    use std::io::Write;
    let mut reader = resp_reader(&mut resp);
    let mut buf = vec![0u8; CHUNK];
    loop {
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("The connection broke: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("Can't write the file: {e}"))?;
        if let Ok(mut l) = live.lock() {
            l.downloaded += n as u64;
            if let Some(p) = l.parts.first_mut() {
                p.done += n as u64;
                if p.end < p.done {
                    p.end = p.done;
                }
            }
        }
    }
    if let Ok(mut l) = live.lock() {
        if let Some(t) = l.total {
            if l.downloaded < t {
                return Err("The connection closed before the whole file came".into());
            }
        }
        l.total = Some(l.downloaded);
    }
    Ok(())
}

fn resp_reader(resp: &mut ureq::Response) -> Box<dyn Read + Send + 'static> {
    // ureq gives the body once; a stand-in response is left behind.
    let taken = std::mem::replace(resp, ureq::Response::new(204, "No Content", "").expect("response"));
    taken.into_reader()
}

/// Take a part to download: one nobody has, else half of the biggest one running.
fn claim(live: &Arc<Mutex<Live>>) -> Option<u64> {
    let mut l = live.lock().ok()?;
    if let Some(i) = l.parts.iter().position(|p| !p.active && p.left() > 0) {
        l.parts[i].active = true;
        l.parts[i].info = "Connecting...".into();
        return Some(l.parts[i].start);
    }
    let (i, biggest) = l
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.active)
        .max_by_key(|(_, p)| p.left())
        .map(|(i, p)| (i, p.left()))?;
    if biggest < MIN_SPLIT * 2 {
        return None;
    }
    let p = &l.parts[i];
    let at = p.start + p.done + biggest / 2;
    let end = p.end;
    l.parts[i].end = at;
    l.parts.push(Part { start: at, end, done: 0, active: true, info: "Connecting...".into() });
    l.parts.sort_by_key(|p| p.start);
    Some(at)
}

fn connection(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    file: &File,
    live: &Arc<Mutex<Live>>,
    stop: &AtomicBool,
    first: &Mutex<Option<(u64, ureq::Response)>>,
) -> Result<(), String> {
    let mut errors = 0u32;
    let mut patience = super::gate::Patience::default();
    loop {
        // A turn at the site first (see gate.rs): every download from it shares its pace.
        let Some(turn) = super::gate::wait_turn(url, stop) else {
            return Err(super::STOPPED.into());
        };
        // Parts move in the list as they are split: a part is known by where it starts.
        let Some(start) = claim(live) else { return Ok(()) };
        set_info(live, start, "Receiving data...");
        let result = fetch_part(agent, url, headers, file, live, stop, first, start);
        match result {
            Ok(()) => {
                errors = 0;
                turn.ok();
                release(live, start, "");
            }
            // The site wants fewer requests: the gate makes every connection to it wait.
            // Not given up while other connections of ours to it are open.
            Err(e) if busy(&e) => {
                turn.refused(busy_wait(&e));
                release(live, start, &e);
                if !patience.keep_trying(url) {
                    return Err(e);
                }
            }
            Err(e) => {
                release(live, start, &e);
                if stopped(stop) {
                    return Err(super::STOPPED.into());
                }
                errors += 1;
                if errors > 6 || e.contains("(HTTP 4") || e == LINK_DEAD {
                    return Err(e);
                }
                drop(turn);
                std::thread::sleep(Duration::from_secs(1 << errors.min(4)));
            }
        }
    }
}

fn set_info(live: &Arc<Mutex<Live>>, start: u64, info: &str) {
    if let Ok(mut l) = live.lock() {
        if let Some(p) = l.parts.iter_mut().find(|p| p.start == start) {
            p.info = info.to_string();
        }
    }
}

fn release(live: &Arc<Mutex<Live>>, start: u64, info: &str) {
    if let Ok(mut l) = live.lock() {
        if let Some(p) = l.parts.iter_mut().find(|p| p.start == start) {
            p.active = false;
            p.info = info.to_string();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_part(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    file: &File,
    live: &Arc<Mutex<Live>>,
    stop: &AtomicBool,
    first: &Mutex<Option<(u64, ureq::Response)>>,
    start: u64,
) -> Result<(), String> {
    let (from, end, whole) = {
        let l = live.lock().map_err(|_| "lock")?;
        let whole = l.total;
        let p = l.parts.iter().find(|p| p.start == start).ok_or("part gone")?;
        (p.start + p.done, p.end, whole)
    };
    if from >= end {
        return Ok(());
    }
    // The first answer, when it starts right here; else a new request for this part.
    let given = first.lock().ok().and_then(|mut f| {
        if f.as_ref().is_some_and(|(at, _)| *at == from) { f.take().map(|(_, r)| r) } else { None }
    });
    let mut resp = match given {
        Some(r) => r,
        None => {
            let r = get(agent, url, headers, Some((from, Some(end - 1))))?;
            if r.status() != 206 {
                return Err("The server stopped sending parts of the file".into());
            }
            // Another size is another file: its bytes don't belong in this one.
            if let (Some(is), Some(was)) = (probe_of(&r).total, whole) {
                if is != was {
                    return Err(LINK_DEAD.into());
                }
            }
            r
        }
    };
    let mut reader = resp_reader(&mut resp);
    let mut buf = vec![0u8; CHUNK];
    let mut pos = from;
    loop {
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        // The part may have been split meanwhile: its end is read again each time.
        let end = {
            let l = live.lock().map_err(|_| "lock")?;
            l.parts.iter().find(|p| p.start == start).map(|p| p.end).unwrap_or(pos)
        };
        if pos >= end {
            return Ok(());
        }
        let want = ((end - pos) as usize).min(CHUNK);
        let n = reader.read(&mut buf[..want]).map_err(|e| format!("The connection broke: {e}"))?;
        if n == 0 {
            return Err("The server closed the connection".into());
        }
        write_at(file, &buf[..n], pos).map_err(|e| format!("Can't write the file: {e}"))?;
        pos += n as u64;
        if let Ok(mut l) = live.lock() {
            l.downloaded += n as u64;
            if let Some(p) = l.parts.iter_mut().find(|p| p.start == start) {
                p.done += n as u64;
            }
        }
    }
}

/// Mark the file sparse, so writing far into it does not first fill the gap with zeros.
#[cfg(windows)]
fn make_sparse(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    let mut got = 0u32;
    // Not every drive can (FAT32, exFAT): the download still works there, only slower to start.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle() as _,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut got,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(not(windows))]
fn make_sparse(_file: &File) {}

#[cfg(windows)]
fn write_at(file: &File, buf: &[u8], mut at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut buf = buf;
    while !buf.is_empty() {
        let n = file.seek_write(buf, at)?;
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(not(windows))]
fn write_at(file: &File, buf: &[u8], at: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buf, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_names() {
        assert_eq!(disposition_name("attachment; filename=\"a b.zip\"").unwrap(), "a b.zip");
        assert_eq!(
            disposition_name("attachment; filename=x.zip; filename*=UTF-8''%E0%A6%95.zip").unwrap(),
            "ক.zip"
        );
    }

    #[cfg(windows)]
    #[test]
    fn writing_far_into_a_big_file_does_not_wait_for_zeros() {
        let path = std::env::temp_dir().join(format!("md-sparse-{}.mdpart", std::process::id()));
        let file = OpenOptions::new().create(true).read(true).write(true).truncate(true).open(&path).unwrap();
        make_sparse(&file);
        let size = 6u64 << 30;
        file.set_len(size).unwrap();
        let t = std::time::Instant::now();
        write_at(&file, &[7u8; CHUNK], size - CHUNK as u64).unwrap();
        file.sync_all().unwrap();
        let took = t.elapsed();
        drop(file);
        let _ = std::fs::remove_file(&path);
        assert!(took < Duration::from_secs(2), "a write at 6 GB took {took:?}");
    }

    #[test]
    fn a_free_connection_takes_half_of_the_biggest_part() {
        let live = Arc::new(Mutex::new(Live {
            parts: vec![Part { start: 0, end: 10_000_000, done: 0, active: true, info: String::new() }],
            ..Default::default()
        }));
        let start = claim(&live).unwrap();
        let l = live.lock().unwrap();
        assert_eq!(l.parts.len(), 2);
        assert_eq!(l.parts[0].end, 5_000_000);
        assert_eq!(start, 5_000_000);
        assert_eq!(l.parts[1].end, 10_000_000);
    }
}
