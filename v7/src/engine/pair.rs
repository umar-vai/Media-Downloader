//! A video and its sound as two tracks (Instagram's chats, reels and stories, Facebook): both
//! are downloaded at once by the file engine, then joined into one MP4 by ffmpeg (no
//! re-encoding: seconds, whatever the length).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Live, Request, http, stopped, tools};

fn set(live: &Arc<Mutex<Live>>, f: impl FnOnce(&mut Live)) {
    if let Ok(mut l) = live.lock() {
        f(&mut l);
    }
}

pub fn download(req: &Request, live: &Arc<Mutex<Live>>, stop: &Arc<AtomicBool>) -> Result<PathBuf, String> {
    let item = &req.item;
    // No sound track was seen: the video track alone is the file.
    if item.audio_url.is_empty() {
        return http::download(req, live, stop);
    }
    let ffmpeg = tools::ffmpeg(&|s| set(live, |l| l.stage = s.to_string()))?;
    set(live, |l| {
        l.stage = "Receiving video and sound...".into();
        l.parts.clear();
        l.resumable = Some(true);
    });

    // Each track is a download of its own, beside the file, with its own figures.
    let track = |url: &str, name: String| {
        let mut sub = item.clone();
        sub.url = url.to_string();
        sub.name = name;
        sub.parts.clear();
        sub.downloaded = 0;
        sub.size = None;
        Request { item: sub, connections: req.connections.min(4) }
    };
    let video_req = track(&item.url, format!(".{}.video.mp4", item.id));
    let audio_req = track(&item.audio_url, format!(".{}.audio.m4a", item.id));
    let video_live = Arc::new(Mutex::new(Live::default()));
    let audio_live = Arc::new(Mutex::new(Live::default()));
    let run = |r: Request, l: Arc<Mutex<Live>>, s: Arc<AtomicBool>| std::thread::spawn(move || http::download(&r, &l, &s));
    let v = run(video_req, video_live.clone(), stop.clone());
    let a = run(audio_req, audio_live.clone(), stop.clone());
    // Both tracks' figures, together, until both are done.
    while !(v.is_finished() && a.is_finished()) {
        std::thread::sleep(Duration::from_millis(200));
        let (vl, al) = (video_live.lock().map(|l| l.clone()).unwrap_or_default(), audio_live.lock().map(|l| l.clone()).unwrap_or_default());
        set(live, |l| {
            l.downloaded = vl.downloaded + al.downloaded;
            l.total = match (vl.total, al.total) {
                (Some(x), Some(y)) => Some(x + y),
                _ => None,
            };
        });
    }
    let video = v.join().map_err(|_| "The video track's download stopped".to_string())?;
    let audio = a.join().map_err(|_| "The sound track's download stopped".to_string())?;
    let cleanup = |p: &Result<PathBuf, String>| {
        if let Ok(p) = p {
            let _ = std::fs::remove_file(p);
        }
    };
    if stopped(stop) {
        cleanup(&video);
        cleanup(&audio);
        return Err(super::STOPPED.into());
    }
    let (video, audio) = match (video, audio) {
        (Ok(v), Ok(a)) => (v, a),
        (Err(e), other) => {
            cleanup(&other);
            return Err(format!("Video track: {e}"));
        }
        (other, Err(e)) => {
            // No sound to be had: the video alone is better than nothing.
            crate::util::log(&format!("sound track failed ({e}): the video is kept alone"));
            let target = item.path();
            let _ = std::fs::remove_file(&target);
            std::fs::rename(other.as_ref().map_err(|e| e.clone())?, &target).map_err(|e| e.to_string())?;
            return Ok(target);
        }
    };

    let target = item.path();
    let joined = item.folder.join(format!(".{}.joined.mp4", item.id));
    let size = |f: &PathBuf| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let expected = size(&video) + size(&audio);
    let mut c = tools::command(&ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&video)
        .arg("-i")
        .arg(&audio)
        .args(["-map", "0:v:0", "-map", "1:a:0", "-c", "copy", "-movflags", "+faststart"])
        .arg(&joined);
    let out = match super::run_joining(c, &joined, expected, true, live, "Joining video and sound...", (0.0, 1.0), stop) {
        Ok(o) => o,
        Err(e) => {
            if e == super::STOPPED {
                cleanup(&Ok(video.clone()));
                cleanup(&Ok(audio.clone()));
            }
            return Err(e);
        }
    };
    if !out.status.success() || !joined.is_file() {
        let _ = std::fs::remove_file(&joined);
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Couldn't join video and sound: {}", err.lines().last().unwrap_or("ffmpeg failed")));
    }
    let _ = std::fs::remove_file(&video);
    let _ = std::fs::remove_file(&audio);
    if target.exists() {
        let _ = std::fs::remove_file(&target);
    }
    std::fs::rename(&joined, &target).map_err(|e| format!("Can't name the finished file: {e}"))?;
    Ok(target)
}
