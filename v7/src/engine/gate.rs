//! One site's pace, shared by every download from it. When a site answers "too many requests"
//! (HTTP 429) or "busy" (503), every connection to it, in every download, waits together, and
//! fewer of them go at once afterwards; the number grows back slowly as the site answers again.
//! Without this, twelve episodes from one site (each over many connections) keep knocking
//! while the site is saying no, and each download gives up after a few tries.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::stopped;

/// The shortest and longest a site is left alone after it says no.
const MIN_QUIET: Duration = Duration::from_secs(5);
const MAX_QUIET: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Site {
    active: usize,
    /// How many connections may go at once; None until the site first says no.
    limit: Option<usize>,
    quiet_until: Option<Instant>,
    /// When it last said no: answers to requests sent before that are the same "no".
    last_no: Option<Instant>,
    strikes: u32,
    /// Good answers since the limit last changed.
    good: usize,
}

fn sites() -> &'static Mutex<HashMap<String, Site>> {
    static SITES: OnceLock<Mutex<HashMap<String, Site>>> = OnceLock::new();
    SITES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default()
}

/// A connection's turn at a site; the site gets the place back when it is dropped.
pub struct Turn {
    host: String,
    started: Instant,
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Ok(mut all) = sites().lock() {
            if let Some(s) = all.get_mut(&self.host) {
                s.active = s.active.saturating_sub(1);
            }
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
        if let Ok(mut all) = sites().lock() {
            let s = all.entry(host.clone()).or_default();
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
        if let Ok(mut all) = sites().lock() {
            if let Some(s) = all.get_mut(&self.host) {
                s.good += 1;
                if let Some(l) = s.limit {
                    if s.good >= l * 4 {
                        s.good = 0;
                        s.strikes = s.strikes.saturating_sub(1);
                        // Back to no limit once it is well above what was asked of the site.
                        s.limit = (l < 32).then_some(l + 1);
                    }
                }
            }
        }
    }

    /// The site said "too many" or "busy": all its connections wait, and fewer go at once.
    /// `retry_after` is the site's own wait in seconds, when it gave one.
    pub fn refused(&self, retry_after: Option<u64>) {
        let Ok(mut all) = sites().lock() else { return };
        let Some(s) = all.get_mut(&self.host) else { return };
        let now = Instant::now();
        // A request sent before the last "no" got the same "no": it is not another.
        let again = s.last_no.is_some_and(|t| self.started < t);
        if !again {
            s.strikes += 1;
            s.good = 0;
            // Half the connections that were going (this one included) from now on.
            let going = s.limit.map_or(s.active, |l| l.min(s.active)).max(1);
            s.limit = Some((going / 2).max(1));
            s.last_no = Some(now);
        }
        let ours = MIN_QUIET * 2u32.pow(s.strikes.saturating_sub(1).min(5));
        let wait = retry_after.map(Duration::from_secs).unwrap_or(ours).clamp(MIN_QUIET, MAX_QUIET);
        let until = now + wait;
        if s.quiet_until.is_none_or(|t| t < until) {
            s.quiet_until = Some(until);
        }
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
        {
            let all = sites().lock().unwrap();
            let s = &all["gate-test-a.example"];
            assert_eq!(s.limit, Some(4));
            assert_eq!(s.strikes, 1);
            assert!(s.quiet_until.unwrap() > Instant::now());
        }
        let started = Instant::now();
        let t = wait_turn(url, &stop).unwrap();
        assert!(started.elapsed() >= Duration::from_secs(4), "waited for the quiet");
        drop(t);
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
    fn retry_after_in_seconds() {
        assert_eq!(retry_after(Some(" 30 ")), Some(30));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")), None);
        assert_eq!(retry_after(None), None);
    }
}
