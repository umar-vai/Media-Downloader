//! An HLS stream (.m3u8, what the browser extension catches from a player): its pieces are
//! fetched in parallel, a piece disguised as a PNG picture is cut back to its video, and ffmpeg
//! joins them into one MP4 without re-encoding. Anything this doesn't handle (encrypted pieces,
//! separate audio) goes to yt-dlp instead.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Live, Part, Request, headers_for, stopped};

/// The download is left to yt-dlp: an error starting with this.
pub const USE_YTDLP: &str = "use-yt-dlp:";

fn fetch_text(agent: &ureq::Agent, url: &str, headers: &[(String, String)]) -> Result<(String, String), String> {
    let mut r = agent.get(url);
    for (k, v) in headers {
        r = r.set(k, v);
    }
    let resp = r.call().map_err(|e| format!("The playlist could not be read: {e}"))?;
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

/// The variant to download from a master playlist: the highest at or under `quality`.
fn pick_variant(text: &str, base: &str, quality: &str) -> Result<Option<String>, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut variants: Vec<(u32, u64, String)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("#EXT-X-MEDIA:") && attr(l, "TYPE") == Some("AUDIO") && attr(l, "URI").is_some() {
            return Err(format!("{USE_YTDLP} separate audio"));
        }
        if let Some(rest) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let height = attr(rest, "RESOLUTION")
                .and_then(|r| r.split('x').nth(1))
                .and_then(|h| h.parse().ok())
                .unwrap_or(0);
            let bw = attr(rest, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            if let Some(uri) = lines[i + 1..].iter().find(|x| !x.is_empty() && !x.starts_with('#')) {
                variants.push((height, bw, join(base, uri)));
            }
        }
    }
    if variants.is_empty() {
        return Ok(None);
    }
    let limit: Option<u32> = quality.trim_end_matches('p').parse().ok();
    variants.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    let chosen = limit
        .and_then(|h| variants.iter().find(|v| v.0 > 0 && v.0 <= h))
        .unwrap_or(&variants[0]);
    Ok(Some(chosen.2.clone()))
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
    let agent = super::http::agent();
    let headers = headers_for(item, &item.url);
    let set = |f: &dyn Fn(&mut Live)| {
        if let Ok(mut l) = live.lock() {
            f(&mut l);
        }
    };
    set(&|l| l.stage = "Reading the playlist...".into());
    let (text, base) = fetch_text(&agent, &item.url, &headers)?;
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(format!("{USE_YTDLP} not a playlist"));
    }
    let (text, base) = match pick_variant(&text, &base, &item.quality)? {
        Some(v) => fetch_text(&agent, &v, &headers)?,
        None => (text, base),
    };
    if !text.contains("#EXT-X-ENDLIST") {
        return Err(format!("{USE_YTDLP} live stream"));
    }
    let media = read_media(&text, &base)?;
    let ffmpeg = super::tools::ffmpeg(&|s| set(&|l| l.stage = s.to_string()))?;

    let target = item.path();
    let work = item.folder.join(format!(".{}.mdhls", item.id));
    std::fs::create_dir_all(&work).map_err(|e| format!("Can't write in the folder: {e}"))?;
    let n = media.pieces.len();
    let piece_file = |i: usize| work.join(format!("{i:06}.part"));
    let have: Vec<bool> = (0..n).map(|i| piece_file(i).is_file()).collect();
    let done_bytes: u64 = (0..n).filter(|&i| have[i]).filter_map(|i| std::fs::metadata(piece_file(i)).ok()).map(|m| m.len()).sum();
    let done_count = have.iter().filter(|h| **h).count();
    // The size is guessed from the pieces so far, as they come.
    set(&|l| {
        l.downloaded = done_bytes;
        l.total = None;
        l.resumable = Some(true);
        l.stage = format!("Receiving data... ({done_count} of {n} pieces)");
        l.parts = vec![Part { start: 0, end: n as u64, done: done_count as u64, active: true, info: "Receiving data...".into() }];
    });

    if let Some(init) = &media.init {
        let f = work.join("init.part");
        if !f.is_file() {
            get_piece(&agent, init, &headers, &f, stop)?;
        }
    }

    let next = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(done_count));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let pieces = Arc::new(media.pieces);
    let have = Arc::new(have);
    let mut threads = Vec::new();
    for _ in 0..req.connections.clamp(1, 16) {
        let (agent, headers, pieces, have, next, finished, failure, live, stop, work) = (
            agent.clone(),
            headers.clone(),
            pieces.clone(),
            have.clone(),
            next.clone(),
            finished.clone(),
            failure.clone(),
            live.clone(),
            stop.clone(),
            work.clone(),
        );
        threads.push(std::thread::spawn(move || {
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
                let file = work.join(format!("{i:06}.part"));
                let mut tries = 0;
                loop {
                    match get_piece(&agent, &pieces[i], &headers, &file, &stop) {
                        Ok(bytes) => {
                            let k = finished.fetch_add(1, Ordering::SeqCst) + 1;
                            if let Ok(mut l) = live.lock() {
                                l.downloaded += bytes;
                                // The whole size, guessed from the average piece so far.
                                l.total = Some((l.downloaded as f64 / k as f64 * pieces.len() as f64) as u64);
                                l.stage = format!("Receiving data... ({k} of {} pieces)", pieces.len());
                                if let Some(p) = l.parts.first_mut() {
                                    p.done = k as u64;
                                }
                            }
                            break;
                        }
                        Err(e) => {
                            tries += 1;
                            if stopped(&stop) {
                                return;
                            }
                            if tries > 5 {
                                if let Ok(mut f) = failure.lock() {
                                    *f = Some(e);
                                }
                                return;
                            }
                            std::thread::sleep(Duration::from_secs(1 << tries.min(4)));
                        }
                    }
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
    if let Some(e) = failure.lock().ok().and_then(|f| f.clone()) {
        return Err(e);
    }

    // One stream of all pieces, then ffmpeg makes it an MP4.
    set(&|l| {
        l.stage = "Joining the pieces...".into();
        l.total = Some(l.downloaded);
    });
    let joined = work.join("joined.media");
    {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&joined).map_err(|e| e.to_string())?);
        let init = work.join("init.part");
        if init.is_file() {
            out.write_all(&std::fs::read(&init).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
        for i in 0..n {
            let data = std::fs::read(piece_file(i)).map_err(|e| format!("A piece is missing: {e}"))?;
            out.write_all(&data).map_err(|e| format!("Can't write the file: {e}"))?;
        }
        out.flush().map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("joining.mp4");
    let out = super::tools::command(&ffmpeg)
        .args(["-y", "-v", "error", "-i"])
        .arg(&joined)
        .args(["-c", "copy", "-bsf:a", "aac_adtstoasc", "-movflags", "+faststart"])
        .arg(&tmp)
        .output()
        .map_err(|e| format!("ffmpeg couldn't start: {e}"))?;
    if !out.status.success() || !tmp.is_file() {
        // Some streams refuse the audio filter: once more without it.
        let again = super::tools::command(&ffmpeg)
            .args(["-y", "-v", "error", "-i"])
            .arg(&joined)
            .args(["-c", "copy"])
            .arg(&tmp)
            .output()
            .map_err(|e| e.to_string())?;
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

fn get_piece(agent: &ureq::Agent, url: &str, headers: &[(String, String)], file: &Path, stop: &AtomicBool) -> Result<u64, String> {
    let mut r = agent.get(url);
    for (k, v) in headers {
        r = r.set(k, v);
    }
    let resp = r.call().map_err(|e| format!("A piece could not be downloaded: {e}"))?;
    let mut data = Vec::new();
    let mut reader = resp.into_reader().take(1 << 30);
    let mut buf = [0u8; 64 * 1024];
    loop {
        if stopped(stop) {
            return Err(super::STOPPED.into());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("A piece broke off: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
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
        assert_eq!(pick_variant(m, "https://a.com/x/master.m3u8", "720p").unwrap().unwrap(), "https://a.com/x/mid.m3u8");
        assert_eq!(pick_variant(m, "https://a.com/x/master.m3u8", "Best available").unwrap().unwrap(), "https://a.com/x/hi.m3u8");
    }
}
