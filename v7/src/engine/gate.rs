//! One site's pace, shared by every download from it, on any site. When a site answers "too
//! many requests" (HTTP 429) or "busy" (503), every connection to it, in every download, waits
//! together, and fewer of them go at once afterwards; the number grows back slowly as the site
//! answers again. Without this, twelve episodes from one site (each over many connections) keep
//! knocking while the site is saying no, and each download gives up after a few tries.
//!
//! A refused connection doesn't give up while other connections of ours to that site are open
//! (the site is busy with those: it answers again when they end). With none of ours open it
//! keeps asking for `GIVE_UP`, then the download stops (and the app starts it again later).
//!
//! What a site allows is remembered (`site-limits.json` in the app's folder): the next time,
//! even after a restart, downloads from it start with that many connections at once instead of
//! learning it again by being refused. A remembered number grows back as the site answers, and
//! is forgotten after `FORGET`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::stopped;

/// The shortest and longest a site is left alone after it says no.
const MIN_QUIET: Duration = Duration::from_secs(5);
const MAX_QUIET: Duration = Duration::from_secs(120);
/// How long a site that keeps refusing is asked, with none of our connections open to it.
pub const GIVE_UP: Duration = Duration::from_secs(5 * 60);
/// A limit no longer needed: the site took this many at once without complaint.
const NO_LIMIT_FROM: usize = 32;
/// A remembered limit not seen again for this long is forgotten.
const FORGET: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Default)]
struct Site {
    active: usize,
    /// How many connections may go at once; None while the site has never said no.
    limit: Option<usize>,
    quiet_until: Option<Instant>,
    /// When it last said no: answers to requests sent before that are the same "no".
    last_no: Option<Instant>,
    strikes: u32,
    /// Good answers since the limit last changed.
    good: usize,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
struct Kept {
    limit: usize,
    /// When it was learned or last changed (seconds since 1970).
    at: i64,
}

#[derive(Default)]
struct State {
    sites: HashMap<String, Site>,
    kept: HashMap<String, Kept>,
    file: Option<PathBuf>,
}

impl State {
    fn site(&mut self, host: &str) -> &mut Site {
        let kept = self.kept.get(host).copied();
        self.sites.entry(host.to_string()).or_insert_with(|| Site { limit: kept.map(|k| k.limit), ..Site::default() })
    }

    /// The site's limit changed: kept on disk (or dropped there once it is no longer needed).
    fn remember(&mut self, host: &str) {
        let limit = self.sites.get(host).and_then(|s| s.limit);
        let before = self.kept.get(host).map(|k| k.limit);
        if limit == before {
            return;
        }
        match limit {
            Some(limit) => {
                self.kept.insert(host.to_string(), Kept { limit, at: crate::util::now() });
            }
            None => {
                self.kept.remove(host);
            }
        }
        if let Some(f) = &self.file {
            save_to(f, &self.kept);
        }
    }
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        // Tests don't read or write the user's file.
        let file = (!cfg!(test)).then(|| crate::paths::data_dir().join("site-limits.json"));
        let kept = file.as_deref().map(load_from).unwrap_or_default();
        Mutex::new(State { kept, file, ..State::default() })
    })
}

fn load_from(file: &Path) -> HashMap<String, Kept> {
    let mut kept: HashMap<String, Kept> =
        std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let now = crate::util::now();
    kept.retain(|_, k| now - k.at < FORGET.as_secs() as i64 && k.limit > 0);
    kept
}

fn save_to(file: &Path, kept: &HashMap<String, Kept>) {
    if let Ok(text) = serde_json::to_string_pretty(kept) {
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

/// The server `url` is on: its host, and its port when not the usual one.
fn host_of(url: &str) -> String {
    let Ok(u) = url::Url::parse(url) else { return String::new() };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host,
    }
}

/// A connection's turn at a site; the site gets the place back when it is dropped.
pub struct Turn {
    host: String,
    started: Instant,
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Ok(mut st) = state().lock() {
            let s = st.site(&self.host);
            s.active = s.active.saturating_sub(1);
        }
    }
}

/// Wait for a turn at `url`'s site: while it wants quiet, or while its connections are all
/// busy. None when the download was stopped meanwhile.
pub fn wait_turn(url: &str, stop: &AtomicBool) -> Option<Turn> {
    let host = host_of(url);
    loop {
        if stopped(stop) {
            return None;
        }
        if let Ok(mut st) = state().lock() {
            let s = st.site(&host);
            let now = Instant::now();
            let quiet = s.quiet_until.is_some_and(|t| now < t);
            if !quiet && s.limit.is_none_or(|l| s.active < l) {
                s.active += 1;
                return Some(Turn { host, started: now });
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

impl Turn {
    /// The site answered: after enough good answers one more connection may go at once.
    pub fn ok(&self) {
        let Ok(mut st) = state().lock() else { return };
        let s = st.site(&self.host);
        s.good += 1;
        let Some(l) = s.limit else { return };
        if s.good >= l * 4 {
            s.good = 0;
            s.strikes = s.strikes.saturating_sub(1);
            s.limit = (l + 1 < NO_LIMIT_FROM).then_some(l + 1);
            st.remember(&self.host);
        }
    }

    /// The site said "too many" or "busy": all its connections wait, and fewer go at once.
    /// `retry_after` is the site's own wait in seconds, when it gave one.
    pub fn refused(&self, retry_after: Option<u64>) {
        let Ok(mut st) = state().lock() else { return };
        refuse(&mut st, &self.host, self.started, retry_after, None);
    }
}

fn refuse(st: &mut State, host: &str, started: Instant, retry_after: Option<u64>, going: Option<usize>) {
    let s = st.site(host);
    let now = Instant::now();
    // A request sent before the last "no" got the same "no": it is not another.
    let again = s.last_no.is_some_and(|t| started < t);
    if !again {
        s.strikes += 1;
        s.good = 0;
        // Half the connections that were going (this one included) from now on.
        let going = going.unwrap_or_else(|| s.limit.map_or(s.active, |l| l.min(s.active))).max(1);
        s.limit = Some((going / 2).max(1));
        s.last_no = Some(now);
    }
    let ours = MIN_QUIET * 2u32.pow(s.strikes.saturating_sub(1).min(5));
    let wait = retry_after.map(Duration::from_secs).unwrap_or(ours).clamp(MIN_QUIET, MAX_QUIET);
    let until = now + wait;
    if s.quiet_until.is_none_or(|t| t < until) {
        s.quiet_until = Some(until);
    }
    if !again {
        st.remember(host);
    }
}

/// How many connections `url`'s site is known to take at once, if it ever said no.
pub fn limit(url: &str) -> Option<usize> {
    state().lock().ok().and_then(|mut st| st.site(&host_of(url)).limit)
}

/// `url`'s site said no to a program that goes its own way (yt-dlp) with `going` connections:
/// remembered as from our own.
pub fn refused_elsewhere(url: &str, going: usize) {
    if let Ok(mut st) = state().lock() {
        refuse(&mut st, &host_of(url), Instant::now(), None, Some(going));
    }
}

/// How long `url`'s site still wants to be left alone, when it said no lately.
pub fn quiet_left(url: &str) -> Option<Duration> {
    let mut st = state().lock().ok()?;
    let until = st.site(&host_of(url)).quiet_until?;
    let left = until.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

/// How many of our connections to `url`'s site are open now.
pub fn open(url: &str) -> usize {
    state().lock().map(|mut st| st.site(&host_of(url)).active).unwrap_or(0)
}

/// Whether to ask a site that refused again: always while other connections of ours to it are
/// open (it is busy with those), else for `GIVE_UP` from when none were.
#[derive(Default)]
pub struct Patience {
    alone_since: Option<Instant>,
}

impl Patience {
    pub fn keep_trying(&mut self, url: &str) -> bool {
        self.keep_trying_for(url, GIVE_UP)
    }

    fn keep_trying_for(&mut self, url: &str, give_up: Duration) -> bool {
        if open(url) > 0 {
            self.alone_since = None;
            return true;
        }
        self.alone_since.get_or_insert_with(Instant::now).elapsed() < give_up
    }
}

/// The site's wait in a Retry-After header, in seconds (a date is not read).
pub fn retry_after(header: Option<&str>) -> Option<u64> {
    header.and_then(|s| s.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_makes_every_connection_wait_and_fewer_go() {
        let url = "https://gate-test-a.example/x.ts";
        let stop = AtomicBool::new(false);
        let turns: Vec<Turn> = (0..8).map(|_| wait_turn(url, &stop).unwrap()).collect();
        // Eight were going; all eight get the same "no": one strike, four may go from now.
        for t in &turns {
            t.refused(Some(0));
        }
        drop(turns);
        assert_eq!(limit(url), Some(4));
        let started = Instant::now();
        let t = wait_turn(url, &stop).unwrap();
        assert!(started.elapsed() >= Duration::from_secs(4), "waited for the quiet");
        // Good answers bring a connection back.
        for _ in 0..16 {
            t.ok();
        }
        assert_eq!(limit(url), Some(5));
    }

    #[test]
    fn a_stop_ends_the_wait() {
        let url = "https://gate-test-b.example/x.ts";
        let stop = AtomicBool::new(false);
        let t = wait_turn(url, &stop).unwrap();
        t.refused(Some(100));
        drop(t);
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(wait_turn(url, &stop).is_none());
    }

    #[test]
    fn no_giving_up_while_ours_are_open() {
        let url = "https://gate-test-c.example/x.ts";
        let stop = AtomicBool::new(false);
        let mut p = Patience::default();
        let other = wait_turn(url, &stop).unwrap();
        assert!(p.keep_trying_for(url, Duration::ZERO), "one of ours is open");
        drop(other);
        assert!(!p.keep_trying_for(url, Duration::ZERO), "alone, and the time is up");
        let mut p = Patience::default();
        assert!(p.keep_trying_for(url, Duration::from_secs(60)), "alone, with time left");
    }

    #[test]
    fn another_programs_refusal_is_learned() {
        let url = "https://gate-test-d.example/watch";
        assert_eq!(limit(url), None);
        refused_elsewhere(url, 8);
        assert_eq!(limit(url), Some(4));
    }

    #[test]
    fn limits_are_kept_on_disk_and_old_ones_forgotten() {
        let dir = std::env::temp_dir().join(format!("mdm-gate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("site-limits.json");
        let now = crate::util::now();
        let mut kept = HashMap::new();
        kept.insert("a.example".to_string(), Kept { limit: 3, at: now });
        kept.insert("old.example".to_string(), Kept { limit: 2, at: now - FORGET.as_secs() as i64 - 1 });
        save_to(&file, &kept);
        let back = load_from(&file);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.get("a.example"), Some(&Kept { limit: 3, at: now }));
        assert!(!back.contains_key("old.example"));
        // A site remembered starts with its limit.
        let mut st = State { kept: back, ..State::default() };
        assert_eq!(st.site("a.example").limit, Some(3));
        assert_eq!(st.site("b.example").limit, None);
    }

    #[test]
    fn retry_after_in_seconds() {
        assert_eq!(retry_after(Some(" 30 ")), Some(30));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")), None);
        assert_eq!(retry_after(None), None);
    }
}
