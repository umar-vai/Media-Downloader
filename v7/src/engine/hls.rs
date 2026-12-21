//! An HLS stream (.m3u8, what the browser extension catches from a player): its pieces are
//! fetched in parallel, a piece disguised as a PNG picture is cut back to its video, and ffmpeg
//! joins them into one MP4 without re-encoding. A separate sound track (EXT-X-MEDIA TYPE=AUDIO)
//! is fetched the same way and joined in. Each piece is its own file, so Stop and Resume (even
//! after Windows was shut down) carry on from the pieces already here. Anything this doesn't
//! handle (encrypted pieces, byte ranges, live streams) goes to yt-dlp instead.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Live, Part, Request, headers_for, stopped};

/// The download is left to yt-dlp: an error starting with this.
pub const USE_YTDLP: &str = "use-yt-dlp:";

/// A piece the site refused for now ("too many requests", "busy"): an error starting with this.
const BUSY: &str = "The site asked to slow down";

/// The start of the error when the network kept failing: the download is started again later
/// from the pieces here, not from the page.
pub const NET_FAILED: &str = "The connection kept failing";

/// How long the pieces may stop coming (the network down, the server not answering) before
/// the download stops; the app then starts it again by itself, keeping the pieces here.
const NET_PATIENCE: Duration = Duration::from_secs(10 * 60);

/// A piece that brings less than `STALL_BYTES` in `STALL_WINDOW` is dropped and asked again
/// (a connection that stays open without sending, which would hang the download).
const STALL_WINDOW: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
const STALL_BYTES: usize = 8 * 1024;

/// A piece whose link the server refuses (403, 404, 410: it expired) is asked this many times,
/// with fresh links from the playlist, before the download stops.
const REFUSED_TRIES: u32 = 4;

/// The server refused the link itself (forbidden, gone): fresh links may help, waiting won't.
fn link_refused(e: &str) -> bool {
    ["status code 401", "status code 403", "status code 404", "status code 410"].iter().any(|c| e.contains(c))
}

/// Whether a failed stream is better downloaded from its page afresh (its links are refused),
/// rather than started again later from the pieces here (the network or a busy site).
pub fn needs_page(e: &str) -> bool {
    !(e.starts_with(NET_FAILED) || e.starts_with(BUSY))
}

/// An error, short enough for the status line (no long link).
fn short(e: &str) -> String {
    let e = e.strip_prefix("A piece could not be downloaded: ").unwrap_or(e);
    let e = match e.find("http") {
        Some(at) => match e[at..].find(": ") {
            Some(end) => format!("{}{}", &e[..at], &e[at + end + 2..]),
            None => e[..at].trim_end_matches([' ', ':']).to_string(),
        },
        None => e.to_string(),
    };
    e.chars().take(80).collect()
}

/// Sleep `d`, or less when the download is stopped.
fn nap(d: Duration, stop: &AtomicBool) {
    let end = Instant::now() + d;
    while Instant::now() < end && !stopped(stop) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The playlists, read again for fresh links when the site's links expire mid-download.
struct Fresh {
    agent: ureq::Agent,
    headers: Vec<(String, String)>,
    video: String,
    audio: Option<String>,
    video_count: usize,
    /// When it was last read (one connection reads it; the others use what it got).
    last: Mutex<Option<Instant>>,
}

impl Fresh {
    fn renew(&self, urls: &Mutex<Vec<String>>) {
        let Ok(mut last) = self.last.lock() else { return };
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
            return;
        }
        *last = Some(Instant::now());
        let read = |url: &str| fetch_text(&self.agent, url, &self.headers).and_then(|(t, b)| read_media(&t, &b)).map(|m| m.pieces);
        let Ok(mut new) = read(&self.video) else { return };
        if new.len() != self.video_count {
            return;
        }
        if let Some(a) = &self.audio {
            match read(a) {
                Ok(more) => new.extend(more),
                Err(_) => return,
            }
        }
        if let Ok(mut u) = urls.lock() {
            if u.len() == new.len() {
                crate::util::log("stream links renewed from the playlist");
                *u = new;
            }
        }
    }
}

/// The error shown for a piece that failed: a site that kept refusing says what to do.
fn told(e: &str) -> String {
    if e.starts_with(BUSY) {
        format!("{e}. The site kept refusing for {} minutes: it is tried again by itself in a while.", super::gate::GIVE_UP.as_secs() / 60)
    } else {
        e.to_string()
    }
}

fn fetch_text(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> Result<(String, String), String> {
    // A connection that times out or drops during the handshake (a busy VPN or proxy) is
    // tried again; an answer from the server (403, 404) is not.
    let mut tries = 0;
    let resp = loop {
        let mut r = agent.get(url);
        for (k, v) in headers {
            r = r.set(k, v);
        }
        match r.call() {
            Ok(resp) => break resp,
            Err(ureq::Error::Transport(_)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(2));
            }
            Err(e) => return Err(format!("The playlist could not be read: {e}")),
        }
    };
    let final_url = resp.get_url().to_string();
    let mut s = String::new();
    resp.into_reader().take(16 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok((s, final_url))
}

fn join(base: &str, rel: &str) -> String {
    url::Url::parse(base)
        .and_then(|b| b.join(rel.trim()))
        .map(|u| u.to_string())
        .unwrap_or_else(|_| rel.trim().to_string())
}

fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    let mut rest = line;
    while let Some(at) = rest.find(&key) {
        let before = rest[..at].chars().last();
        let v = &rest[at + key.len()..];
        if before.is_none_or(|c| c == ',' || c == ':') {
            return Some(if let Some(q) = v.strip_prefix('"') {
                q.split('"').next().unwrap_or("")
            } else {
                v.split(',').next().unwrap_or("")
            });
        }
        rest = v;
    }
    None
}

/// What to download from a master playlist: the video playlist (the highest at or under
/// `quality`) and, when the sound is a track of its own, the sound's playlist.
#[derive(Debug, PartialEq)]
struct Variant {
    video: String,
    audio: Option<String>,
}

fn pick_variant(text: &str, base: &str, quality: &str) -> Result<Option<Variant>, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    // (height, bandwidth, uri, audio group)
    let mut variants: Vec<(u32, u64, String, String)> = Vec::new();
    // (group, default, uri)
    let mut audios: Vec<(String, bool, String)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(rest) = l.strip_prefix("#EXT-X-MEDIA:") {
            if attr(rest, "TYPE") == Some("AUDIO") {
                if let Some(uri) = attr(rest, "URI") {
                    let group = attr(rest, "GROUP-ID").unwrap_or("").to_string();
                    let default = attr(rest, "DEFAULT").is_some_and(|d| d.eq_ignore_ascii_case("YES"));
                    audios.push((group, default, join(base, uri)));
                }
            }
        }
        if let Some(rest) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let height = attr(rest, "RESOLUTION")
                .and_then(|r| r.split('x').nth(1))
                .and_then(|h| h.parse().ok())
                .unwrap_or(0);
            let bw = attr(rest, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            let group = attr(rest, "AUDIO").unwrap_or("").to_string();
            if let Some(uri) = lines[i + 1..].iter().find(|x| !x.is_empty() && !x.starts_with('#')) {
                variants.push((height, bw, join(base, uri), group));
            }
        }
    }
    if variants.is_empty() {
        if !audios.is_empty() {
            return Err(format!("{USE_YTDLP} sound only"));
        }
        return Ok(None);
    }
    let limit: Option<u32> = quality.trim_end_matches('p').parse().ok();
    variants.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    let chosen = limit
        .and_then(|h| variants.iter().find(|v| v.0 > 0 && v.0 <= h))
        .unwrap_or(&variants[0]);
    // The sound of the chosen video's group: its default track, else its first.
    let in_group: Vec<&(String, bool, String)> = audios.iter().filter(|a| a.0 == chosen.3).collect();
    let audio = in_group.iter().find(|a| a.1).or(in_group.first()).map(|a| a.2.clone());
    Ok(Some(Variant { video: chosen.2.clone(), audio }))
}

struct Media {
    init: Option<String>,
    pieces: Vec<String>,
    duration: f64,
}

fn read_media(text: &str, base: &str) -> Result<Media, String> {
    let mut m = Media { init: None, pieces: Vec::new(), duration: 0.0 };
    for l in text.lines().map(str::trim) {
        if let Some(rest) = l.strip_prefix("#EXT-X-KEY:") {
            if attr(rest, "METHOD").is_some_and(|x| x != "NONE") {
                return Err(format!("{USE_YTDLP} encrypted"));
            }
        } else if l.starts_with("#EXT-X-BYTERANGE") {
            return Err(format!("{USE_YTDLP} byte ranges"));
        } else if let Some(rest) = l.strip_prefix("#EXT-X-MAP:") {
            if attr(rest, "BYTERANGE").is_some() {
                return Err(format!("{USE_YTDLP} byte ranges"));
            }
            m.init = attr(rest, "URI").map(|u| join(base, u));
        } else if let Some(rest) = l.strip_prefix("#EXTINF:") {
            m.duration += rest.split(',').next().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
        } else if !l.is_empty() && !l.starts_with('#') {
            m.pieces.push(join(base, l));
        }
    }
    if m.pieces.is_empty() {
        return Err(format!("{USE_YTDLP} no pieces"));
    }
    Ok(m)
}

/// A piece's real start: a PNG (or another picture) put in front of the video is cut off.
pub fn strip_disguise(data: &[u8]) -> &[u8] {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let looks_hidden = data.starts_with(PNG) || data.starts_with(b"\xff\xd8\xff") || data.starts_with(b"GIF8") || data.starts_with(b"BM");
    if !looks_hidden {
        return data;
    }
    // MPEG-TS: sync bytes every 188.
    for i in 0..data.len().min(1 << 20) {
        if data[i] == 0x47 && (1..4).all(|k| data.get(i + 188 * k).is_none_or(|&b| b == 0x47)) && data.len() > i + 188 {
            return &data[i..];
        }
    }
    // Fragmented MP4: a box named moof / ftyp / styp.
    for name in [b"ftyp", b"styp", b"moof"] {
        if let Some(at) = data.windows(4).position(|w| w == name) {
            if at >= 4 {
                return &data[at - 4..];
            }
        }
    }
    data
}

pub fn download(req: &Request, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    let item = &req.item;
    let mut agent = super::http::agent_for(&item.url);
    let headers = headers_for(item, &item.url);
    let set = |f: &dyn Fn(&mut Live)| {
        if let Ok(mut l) = live.lock() {
            f(&mut l);
        }
    };
    set(&|l| l.stage = "Reading the playlist...".into());
    let (text, base) = match fetch_text(&agent, &item.url, &headers) {
        // The proxy could not reach the site: once more, direct.
        Err(e) if e.contains("Connection Failed") || e.contains("timed out") => {
            if !super::proxy::avoid(&item.url) {
                return Err(e);
            }
            agent = super::http::agent_for(&item.url);
            fetch_text(&agent, &item.url, &headers)?
        }
        other => other?,
    };
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(format!("{USE_YTDLP} not a playlist"));
    }
    let variant = pick_variant(&text, &base, &item.quality)?;
    let (text, base) = match &variant {
        Some(v) => fetch_text(&agent, &v.video, &headers)?,
        None => (text, base),
    };
    if !text.contains("#EXT-X-ENDLIST") {
        return Err(format!("{USE_YTDLP} live stream"));
    }
    let media = read_media(&text, &base)?;
    let audio_media = match variant.as_ref().and_then(|v| v.audio.as_ref()) {
        Some(a) => {
            let (atext, abase) = fetch_text(&agent, a, &headers)?;
            if !atext.contains("#EXT-X-ENDLIST") {
                return Err(format!("{USE_YTDLP} live stream"));
            }
            Some(read_media(&atext, &abase)?)
        }
        None => None,
    };
    let ffmpeg = super::tools::ffmpeg(&|s| set(&|l| l.stage = s.to_string()))?;

    let target = item.path();
    let work = item.folder.join(format!(".{}.mdhls", item.id));
    std::fs::create_dir_all(&work).map_err(|e| format!("Can't write in the folder: {e}"))?;
    // What an earlier yt-dlp try of this download left (it can't be used here).
    super::ytdlp::remove_leftovers(item);
    // Every piece to fetch, the video's then the sound's, each with its own file.
    let mut all: Vec<(String, PathBuf)> = media.pieces.iter().enumerate().map(|(i, u)| (u.clone(), work.join(format!("{i:06}.part")))).collect();
    let video_count = all.len();
    if let Some(a) = &audio_media {
        all.extend(a.pieces.iter().enumerate().map(|(i, u)| (u.clone(), work.join(format!("a{i:06}.part")))));
    }
    let n = all.len();
    let have: Vec<bool> = all.iter().map(|(_, f)| f.is_file()).collect();
    let done_bytes: u64 = all.iter().zip(&have).filter(|(_, h)| **h).filter_map(|((_, f), _)| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
    let done_count = have.iter().filter(|h| **h).count();
    // The size is guessed from the pieces so far, as they come.
    set(&|l| {
        l.downloaded = done_bytes;
        // The size, guessed from the pieces here (the pieces that come refine it).
        l.total = (done_count > 0).then(|| (done_bytes as f64 / done_count as f64 * n as f64) as u64);
        l.resumable = Some(true);
        l.stage = format!("Receiving data... ({done_count} of {n} pieces)");
        l.parts = vec![Part { start: 0, end: n as u64, done: done_count as u64, active: true, info: "Receiving data...".into() }];
    });

    for (init, name) in [(&media.init, "init.part"), (&audio_media.as_ref().and_then(|a| a.init.clone()), "ainit.part")] {
        if let Some(init) = init {
            let f = work.join(name);
            if !f.is_file() {
                let mut patience = super::gate::Patience::default();
                let mut tries = 0u32;
                loop {
                    match get_piece(&agent, init, &headers, &f, stop, None) {
                        Err(e) if e.starts_with(BUSY) && patience.keep_trying(init) => {}
                        // The network: asked again a few times before the download stops.
                        Err(e) if !e.starts_with(BUSY) && !link_refused(&e) && !stopped(stop) && tries < 6 => {
                            tries += 1;
                            set(&|l| l.stage = format!("Connection problem, trying again ({})", short(&e)));
                            nap(Duration::from_secs(2 << tries.min(4)), stop);
                        }
                        Err(e) if !e.starts_with(BUSY) && !link_refused(&e) && !stopped(stop) => {
                            return Err(format!("{NET_FAILED} ({e})"));
                        }
                        other => break other.map_err(|e| told(&e))?,
                    };
                };
            }
        }
    }

    let next = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(done_count));
    // The bytes of the finished pieces (the size guess); `downloaded` also counts what is
    // arriving now, so the transfer rate stays steady instead of jumping a piece at a time.
    let piece_bytes = Arc::new(AtomicU64::new(done_bytes));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    // Each piece's link, renewed when the site's links expire mid-download (see `Fresh`).
    let urls = Arc::new(Mutex::new(all.iter().map(|(u, _)| u.clone()).collect::<Vec<_>>()));
    let first_url = all.first().map(|(u, _)| u.clone()).unwrap_or_default();
    let pieces = Arc::new(all);
    let have = Arc::new(have);
    let fresh = Arc::new(Fresh {
        agent: agent.clone(),
        headers: headers.clone(),
        video: variant.as_ref().map_or_else(|| item.url.clone(), |v| v.video.clone()),
        audio: variant.as_ref().and_then(|v| v.audio.clone()),
        video_count,
        last: Mutex::new(None),
    });
    // When a byte last came (any connection), and what a waiting connection is waiting for.
    let moved = Arc::new(Mutex::new(Instant::now()));
    let note: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    // Pieces go over connections that give up sooner on a quiet server (it is asked again).
    let piece_agent = super::http::agent_for_pieces(&item.url);
    let connections = if super::counts_addresses(&item.url) { super::FEW } else { 16 };
    let mut threads = Vec::new();
    for _ in 0..req.connections.clamp(1, connections) {
        let (agent, headers, pieces, have, next, finished, piece_bytes, failure, live, stop) = (
            piece_agent.clone(),
            headers.clone(),
            pieces.clone(),
            have.clone(),
            next.clone(),
            finished.clone(),
            piece_bytes.clone(),
            failure.clone(),
            live.clone(),
            stop.clone(),
        );
        let (urls, fresh, moved, note) = (urls.clone(), fresh.clone(), moved.clone(), note.clone());
        threads.push(std::thread::spawn(move || {
            let fail = |e: String| {
                if let Ok(mut f) = failure.lock() {
                    f.get_or_insert(e);
                }
            };
            let tell = |s: String| {
                if let Ok(mut n) = note.lock() {
                    *n = Some(s);
                }
            };
            loop {
                if stopped(&stop) || failure.lock().map(|f| f.is_some()).unwrap_or(true) {
                    return;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= pieces.len() {
                    return;
                }
                if have[i] {
                    continue;
                }
                let file = &pieces[i].1;
                let (mut net_tries, mut refused) = (0u32, 0u32);
                let mut patience = super::gate::Patience::default();
                loop {
                    let url = urls.lock().map(|u| u[i].clone()).unwrap_or_else(|_| pieces[i].0.clone());
                    match get_piece(&agent, &url, &headers, file, &stop, Some(&live)) {
                        Ok(bytes) => {
                            let k = finished.fetch_add(1, Ordering::SeqCst) + 1;
                            let all = piece_bytes.fetch_add(bytes, Ordering::SeqCst) + bytes;
                            if let Ok(mut l) = live.lock() {
                                // The whole size, guessed from the average piece so far.
                                l.total = Some((all as f64 / k as f64 * pieces.len() as f64) as u64);
                                if let Some(p) = l.parts.first_mut() {
                                    p.done = k as u64;
                                }
                            }
                            if let Ok(mut n) = note.lock() {
                                *n = None;
                            }
                            break;
                        }
                        // The site asks to slow down: the gate makes every connection to it
                        // wait, so this is asked again without a wait of its own; never given
                        // up while other connections of ours to the site are open.
                        Err(e) if e.starts_with(BUSY) && patience.keep_trying(&url) => {}
                        Err(e) => {
                            if stopped(&stop) {
                                return;
                            }
                            if e.starts_with(BUSY) {
                                return fail(told(&e));
                            }
                            // The server refuses the link (it expired): the playlist is read
                            // again for fresh links, a few times, before the download stops
                            // (then the page it came from is read afresh).
                            if link_refused(&e) {
                                refused += 1;
                                if refused > REFUSED_TRIES {
                                    return fail(e);
                                }
                                tell("The site refused a piece: getting fresh links...".into());
                                fresh.renew(&urls);
                                nap(Duration::from_secs(1 << refused), &stop);
                                continue;
                            }
                            // Anything else is the network (dropped, hung, timed out): asked
                            // again and again, for as long as some data came lately. Only when
                            // nothing came for `NET_PATIENCE` does the download stop, keeping
                            // its pieces, and the app starts it again by itself.
                            let quiet_for = moved.lock().map(|m| m.elapsed()).unwrap_or_default();
                            if quiet_for > NET_PATIENCE {
                                return fail(format!("{NET_FAILED} for {} minutes ({e})", NET_PATIENCE.as_secs() / 60));
                            }
                            net_tries += 1;
                            let wait = Duration::from_secs((1u64 << net_tries.min(5)).min(30));
                            tell(format!("Connection problem, trying again in {} s ({})", wait.as_secs(), short(&e)));
                            nap(wait, &stop);
                        }
                    }
                }
            }
        }));
    }
    // While the connections work: the time of the last byte, and a status that says why
    // nothing is coming when nothing is.
    let n = pieces.len();
    let mut last_bytes = live.lock().map(|l| l.downloaded).unwrap_or(0);
    while !threads.iter().all(|t| t.is_finished()) {
        std::thread::sleep(Duration::from_millis(400));
        let bytes = live.lock().map(|l| l.downloaded).unwrap_or(0);
        if bytes != last_bytes {
            last_bytes = bytes;
            if let Ok(mut m) = moved.lock() {
                *m = Instant::now();
            }
        }
        let quiet_for = moved.lock().map(|m| m.elapsed()).unwrap_or_default();
        let k = finished.load(Ordering::SeqCst);
        let why = note.lock().ok().and_then(|n| n.clone());
        let stage = match super::gate::quiet_left(&first_url) {
            Some(left) => format!("The site asked to slow down: waiting {} s... ({k} of {n} pieces)", left.as_secs() + 1),
            None if quiet_for > Duration::from_secs(3) && why.is_some() => format!("{} ({k} of {n} pieces)", why.unwrap_or_default()),
            None if quiet_for > Duration::from_secs(15) => {
                format!("No data for {} s: waiting for the server... ({k} of {n} pieces)", quiet_for.as_secs())
            }
            None => format!("Receiving data... ({k} of {n} pieces)"),
        };
        if let Ok(mut l) = live.lock() {
            l.stage = stage;
        }
    }
    for t in threads {
        let _ = t.join();
    }
    if stopped(stop) {
        return Err(super::STOPPED.into());
    }
    if let Some(e) = failure.lock().ok().and_then(|f| f.clone()) {
        return Err(e);
    }

    // One stream of all pieces, then ffmpeg makes it an MP4.
    // Joining has a bar of its own (as IDM's): the pieces into one stream (the first 40 %),
    // then ffmpeg's MP4 (the rest).
    const LABEL: &str = "Joining the pieces...";
    set(&|l| l.total = Some(l.downloaded));
    super::set_join(live, LABEL, 0.0);
    let size_of = |f: &Path| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let all_bytes: u64 = pieces.iter().map(|(_, f)| size_of(f)).sum::<u64>() + size_of(&work.join("init.part")) + size_of(&work.join("ainit.part"));
    let written = std::cell::Cell::new(0u64);
    let concat = |init: &str, files: &[(String, PathBuf)], to: &Path| -> Result<(), String> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(to).map_err(|e| e.to_string())?);
        let init = work.join(init);
        let mut add = |data: &[u8]| -> Result<(), String> {
            out.write_all(data).map_err(|e| format!("Can't write the file: {e}"))?;
            written.set(written.get() + data.len() as u64);
            super::set_join(live, LABEL, 0.4 * written.get() as f32 / all_bytes.max(1) as f32);
            Ok(())
        };
        if init.is_file() {
            add(&std::fs::read(&init).map_err(|e| e.to_string())?)?;
        }
        for (_, f) in files {
            if stopped(stop) {
                return Err(super::STOPPED.into());
            }
            add(&std::fs::read(f).map_err(|e| format!("A piece is missing: {e}"))?)?;
        }
        out.flush().map_err(|e| e.to_string())
    };
    let joined = work.join("joined.media");
    concat("init.part", &pieces[..video_count], &joined)?;
    let joined_audio = work.join("joined-audio.media");
    let with_audio = audio_media.is_some();
    if with_audio {
        concat("ainit.part", &pieces[video_count..], &joined_audio)?;
    }
    let tmp = target.with_extension("joining.mp4");
    let expected = size_of(&joined) + if with_audio { size_of(&joined_audio) } else { 0 };
    let run = |audio_filter: bool| -> Result<std::process::Output, String> {
        let mut c = super::tools::command(&ffmpeg);
        c.args(["-y", "-v", "error", "-i"]).arg(&joined);
        if with_audio {
            c.arg("-i").arg(&joined_audio).args(["-map", "0:v:0", "-map", "1:a:0"]);
        }
        c.args(["-c", "copy"]);
        if audio_filter {
            c.args(["-bsf:a", "aac_adtstoasc"]);
        }
        c.args(["-movflags", "+faststart"]).arg(&tmp);
        super::run_joining(c, &tmp, expected, true, live, LABEL, (0.4, 1.0), stop)
    };
    let out = run(true)?;
    if !out.status.success() || !tmp.is_file() {
        // Some streams refuse the audio filter: once more without it.
        let again = run(false)?;
        if !again.status.success() {
            return Err(format!("Joining the pieces failed: {}", String::from_utf8_lossy(&again.stderr).trim()));
        }
    }
    if target.exists() {
        let _ = std::fs::remove_file(&target);
    }
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&work);
    let _ = media.duration;
    Ok(target)
}

/// Fetch a piece into `file`; its size on disk. With `live`, its bytes count in `downloaded`
/// as they arrive (taken back again when the piece fails).
fn get_piece(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    file: &Path,
    stop: &AtomicBool,
    live: Option<&Arc<Mutex<Live>>>,
) -> Result<u64, String> {
    let counted = std::cell::Cell::new(0u64);
    let count = |n: i64| {
        if let Some(live) = live {
            if let Ok(mut l) = live.lock() {
                l.downloaded = (l.downloaded as i64 + n).max(0) as u64;
            }
        }
        counted.set((counted.get() as i64 + n) as u64);
    };
    let r = fetch_piece(agent, url, headers, file, stop, &count);
    match &r {
        // What the disguise cut off doesn't count.
        Ok(real) => count(*real as i64 - counted.get() as i64),
        Err(_) => count(-(counted.get() as i64)),
    }
    r
}

fn fetch_piece(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    file: &Path,
    stop: &AtomicBool,
    count: &dyn Fn(i64),
) -> Result<u64, String> {
    // Every download from this site shares its pace (see gate.rs).
    let Some(turn) = super::gate::wait_turn(url, stop) else {
        return Err(super::STOPPED.into());
    };
    let mut r = agent.get(url);
    for (k, v) in headers {
        r = r.set(k, v);
    }
    let resp = match r.call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(code @ (429 | 503), resp)) => {
            turn.refused(super::gate::retry_after(resp.header("Retry-After")));
            return Err(format!("{BUSY} (HTTP {code}): {url}"));
        }
        Err(e) => return Err(format!("A piece could not be downloaded: {e}")),
    };
    turn.ok();
    let mut data = Vec::new();
    let mut reader = resp.into_reader().take(1 << 30);
    let mut buf = [0u8; 64 * 1024];
    // A connection that stays open but (almost) stops sending is dropped: the piece is asked
    // again on a fresh one, instead of the download hanging on it.
    let (mut window, mut in_window) = (Instant::now(), 0usize);
    loop {
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("A piece broke off: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        count(n as i64);
        in_window += n;
        if window.elapsed() >= STALL_WINDOW {
            if in_window < STALL_BYTES {
                return Err("A piece stalled: the server stopped sending".into());
            }
            (window, in_window) = (Instant::now(), 0);
        }
    }
    let real = strip_disguise(&data);
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, real).map_err(|e| format!("Can't write the file: {e}"))?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())?;
    Ok(real.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_in_front_of_a_ts_piece_is_cut() {
        let mut d = b"\x89PNG\r\n\x1a\nIHDRxxxxxx".to_vec();
        let at = d.len();
        for _ in 0..4 {
            let mut pkt = vec![0u8; 188];
            pkt[0] = 0x47;
            d.extend(pkt);
        }
        assert_eq!(strip_disguise(&d).len(), d.len() - at);
    }

    #[test]
    fn the_variant_under_the_quality_is_picked() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5,RESOLUTION=1920x1080\nhi.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=3,RESOLUTION=1280x720\nmid.m3u8\n";
        assert_eq!(pick_variant(m, "https://a.com/x/master.m3u8", "720p").unwrap().unwrap().video, "https://a.com/x/mid.m3u8");
        assert_eq!(pick_variant(m, "https://a.com/x/master.m3u8", "Best available").unwrap().unwrap().video, "https://a.com/x/hi.m3u8");
    }

    #[test]
    fn a_site_that_says_too_many_is_waited_for() {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for n in 0..2 {
                let (mut c, _) = listener.accept().unwrap();
                let mut req = [0u8; 2048];
                let _ = std::io::Read::read(&mut c, &mut req);
                if n == 0 {
                    let _ = write!(c, "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                } else {
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
                }
            }
        });
        let dir = std::env::temp_dir().join(format!("mdm-busy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.part");
        let agent = crate::engine::http::agent_for("http://127.0.0.1/");
        let url = format!("http://127.0.0.1:{port}/p.ts");
        let stop = AtomicBool::new(false);
        let first = get_piece(&agent, &url, &[], &file, &stop, None);
        assert!(first.as_ref().is_err_and(|e| e.starts_with(BUSY)), "{first:?}");
        let started = std::time::Instant::now();
        let again = get_piece(&agent, &url, &[], &file, &stop, None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(again, Ok(3));
        assert!(started.elapsed() >= Duration::from_secs(4), "the site's quiet was kept");
    }

    #[test]
    fn a_piece_counts_as_it_arrives() {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = std::io::Read::read(&mut c, &mut req);
            let size = 20 * 65536;
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n");
            for _ in 0..20 {
                let _ = c.write_all(&[0u8; 65536]);
                let _ = c.flush();
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        let live = Arc::new(Mutex::new(Live::default()));
        let dir = std::env::temp_dir().join(format!("mdm-piece-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.part");
        let (l2, f2) = (live.clone(), file.clone());
        let t = std::thread::spawn(move || {
            get_piece(&crate::engine::http::agent_for("http://127.0.0.1/"), &format!("http://127.0.0.1:{port}/p.ts"), &[], &f2, &AtomicBool::new(false), Some(&l2))
        });
        std::thread::sleep(Duration::from_millis(400));
        let mid = live.lock().unwrap().downloaded;
        let got = t.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(mid > 0 && mid < got, "counted mid-piece: {mid} of {got}");
        assert_eq!(live.lock().unwrap().downloaded, got);
    }

    #[test]
    fn a_server_that_stops_sending_is_dropped_not_waited_for() {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = std::io::Read::read(&mut c, &mut req);
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\n");
            // A trickle: a byte now and then, the connection kept open.
            for _ in 0..60 {
                let _ = c.write_all(b"x");
                let _ = c.flush();
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let dir = std::env::temp_dir().join(format!("mdm-stall-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.part");
        let started = Instant::now();
        let r = get_piece(&crate::engine::http::agent_for_pieces("http://127.0.0.1/"), &format!("http://127.0.0.1:{port}/p.ts"), &[], &file, &AtomicBool::new(false), None);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.as_ref().is_err_and(|e| e.contains("stalled")), "{r:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "given up in time");
    }

    #[test]
    fn a_dropped_network_is_started_again_from_the_pieces_not_the_page() {
        let e = format!("{NET_FAILED} for 10 minutes (A piece broke off: connection reset)");
        assert!(!needs_page(&e));
        assert!(!needs_page(&told(&format!("{BUSY} (HTTP 429): https://x/a.ts"))));
        assert!(needs_page("A piece could not be downloaded: https://x/a.ts: status code 403"));
        assert!(needs_page("The playlist could not be read: https://x/a.m3u8: status code 410"));
        assert!(link_refused("A piece could not be downloaded: https://x/a.ts: status code 403"));
        assert!(!link_refused("A piece broke off: timed out"));
    }

    #[test]
    fn the_status_shows_an_error_without_its_long_link() {
        assert_eq!(short("A piece could not be downloaded: https://cdn.x/a/b/c.ts?t=1: Connection Failed: timed out"), "Connection Failed: timed out");
        assert_eq!(short("A piece stalled: the server stopped sending"), "A piece stalled: the server stopped sending");
    }

    #[test]
    fn a_separate_sound_track_is_downloaded_too() {
        let m = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Hindi\",DEFAULT=NO,URI=\"a_hi.m3u8\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\",DEFAULT=YES,URI=\"a_en.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=3,RESOLUTION=1280x720,AUDIO=\"audio\"\nv720.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=1920x1080,AUDIO=\"audio\"\nv1080.m3u8\n";
        let v = pick_variant(m, "https://a.com/x/master.m3u8", "720p").unwrap().unwrap();
        assert_eq!(v, Variant { video: "https://a.com/x/v720.m3u8".into(), audio: Some("https://a.com/x/a_en.m3u8".into()) });
    }
}
