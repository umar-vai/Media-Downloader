//! The proxy Windows is set to use (Settings → Network → Proxy, which the browser goes through),
//! so downloads leave from the same address as the browser. Sites such as Eporner sign their
//! video links for the address that opened the page (`...&ip=1.2.3.4`): a download that goes
//! another way is refused. With no proxy set, or one that is not running, downloads go direct.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
struct Setting {
    /// "http://127.0.0.1:7890"
    server: Option<String>,
    /// ProxyOverride: hosts that go direct ("*.local", "192.168.*", "<local>").
    bypass: Vec<String>,
}

/// The proxy for `url` ("http://host:port"), or None to go direct.
pub fn for_url(url: &str) -> Option<String> {
    let s = current();
    let server = s.server?;
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    let local = host == "localhost" || host.starts_with("127.") || host == "[::1]";
    if local || (!host.is_empty() && bypassed(&host, &s.bypass)) || avoided(url) {
        return None;
    }
    Some(server)
}

/// The site a link belongs to: `dash-s25-n50-nl-cdn.eporner.com` → `eporner.com`.
pub fn site_of(url: &str) -> String {
    let host = crate::settings::host_of(url);
    let labels: Vec<&str> = host.split('.').collect();
    // co.uk, com.au...: three labels.
    let n = if labels.len() >= 3 && labels[labels.len() - 2].len() <= 3 && labels[labels.len() - 1].len() == 2 { 3 } else { 2 };
    labels[labels.len().saturating_sub(n)..].join(".")
}

static AVOID: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
const AVOID_FOR: Duration = Duration::from_secs(10 * 60);

/// The proxy failed `url`'s site: go direct to that site for a while (both the app's own
/// downloads and yt-dlp). True when this changed the way (a new try is worth it).
pub fn avoid(url: &str) -> bool {
    if current().server.is_none() || avoided(url) {
        return false;
    }
    let site = site_of(url);
    if !site.contains('.') {
        return false;
    }
    crate::util::log(&format!("the proxy is not answering for {site}: going direct for a while"));
    if let Ok(mut a) = AVOID.lock() {
        a.retain(|(_, at)| at.elapsed() < AVOID_FOR);
        a.push((site, Instant::now()));
    }
    true
}

fn avoided(url: &str) -> bool {
    let site = site_of(url);
    AVOID.lock().map(|a| a.iter().any(|(s, at)| *s == site && at.elapsed() < AVOID_FOR)).unwrap_or(false)
}

/// The proxy for links in general (updates, the helper programs), or None.
pub fn any() -> Option<String> {
    current().server
}

/// Read again at most every 15 seconds: turning the proxy on or off counts soon.
fn current() -> Setting {
    static CACHE: Mutex<Option<(Instant, Setting)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, s)) = c.as_ref() {
        if at.elapsed() < Duration::from_secs(15) {
            return s.clone();
        }
    }
    let mut s = read_setting();
    // A proxy that is set but not running (the VPN app was closed): direct.
    if let Some(server) = &s.server {
        if !reachable(server) {
            crate::util::log(&format!("proxy {server} is not answering: going direct"));
            s.server = None;
        }
    }
    *c = Some((Instant::now(), s.clone()));
    s
}

fn reachable(server: &str) -> bool {
    let hostport = server.split("://").nth(1).unwrap_or(server).trim_end_matches('/');
    let Ok(mut addrs) = hostport.to_socket_addrs() else { return false };
    addrs.any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok())
}

#[cfg(windows)]
fn read_setting() -> Setting {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    if reg_dword(KEY, "ProxyEnable") == Some(1) {
        if let Some(server) = reg_string(KEY, "ProxyServer").and_then(|v| parse_server(&v)) {
            let bypass = reg_string(KEY, "ProxyOverride").map(|v| parse_bypass(&v)).unwrap_or_default();
            return Setting { server: Some(server), bypass };
        }
    }
    from_env()
}

#[cfg(not(windows))]
fn read_setting() -> Setting {
    from_env()
}

/// HTTPS_PROXY / HTTP_PROXY, when Windows has no proxy set.
fn from_env() -> Setting {
    let get = |k: &str| std::env::var(k).ok().or_else(|| std::env::var(k.to_lowercase()).ok()).filter(|v| !v.trim().is_empty());
    let server = get("HTTPS_PROXY").or_else(|| get("HTTP_PROXY")).and_then(|v| parse_server(&v));
    let bypass = get("NO_PROXY").map(|v| v.split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect()).unwrap_or_default();
    Setting { server, bypass }
}

/// "127.0.0.1:7890", "http=h:1;https=h:2;socks=h:3" or "http://h:1" → "http://h:port".
/// A SOCKS-only setting is left out (downloads go direct).
fn parse_server(v: &str) -> Option<String> {
    let v = v.trim();
    let one = if v.contains('=') {
        let mut http = None;
        let mut https = None;
        for part in v.split(';') {
            if let Some((k, val)) = part.split_once('=') {
                match k.trim().to_lowercase().as_str() {
                    "https" => https = Some(val.trim()),
                    "http" => http = Some(val.trim()),
                    _ => {}
                }
            }
        }
        https.or(http)?
    } else {
        v.split(';').next()?.trim()
    };
    let rest = match one.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => one,
    };
    let rest = rest.trim_end_matches('/');
    (!rest.is_empty() && rest.contains(':')).then(|| format!("http://{rest}"))
}

fn parse_bypass(v: &str) -> Vec<String> {
    v.split(';').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect()
}

fn bypassed(host: &str, list: &[String]) -> bool {
    list.iter().any(|p| {
        if p == "<local>" {
            !host.contains('.')
        } else if let Some(suffix) = p.strip_prefix('.') {
            host == suffix || host.ends_with(&format!(".{suffix}"))
        } else {
            glob(p, host)
        }
    })
}

/// `*` matches any run of characters.
fn glob(pattern: &str, s: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == s;
    }
    let mut rest = s;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(part) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    true
}

#[cfg(windows)]
fn reg_dword(key: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let (k, n) = (crate::win::wide(key), crate::win::wide(name));
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut value as *mut u32 as *mut _, &mut size) };
    (r == 0).then_some(value)
}

#[cfg(windows)]
fn reg_string(key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let (k, n) = (crate::win::wide(key), crate::win::wide(name));
    let mut buf = vec![0u16; 4096];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size) };
    if r != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_proxy_settings_are_read() {
        assert_eq!(parse_server("127.0.0.1:7890").as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(parse_server("http=a:1;https=b:2;socks=c:3").as_deref(), Some("http://b:2"));
        assert_eq!(parse_server("http://h:8080/").as_deref(), Some("http://h:8080"));
        assert_eq!(parse_server("socks=c:3"), None);
        assert_eq!(parse_server("socks5://c:3"), None);
    }

    #[test]
    fn bypass_list_sends_local_hosts_direct() {
        let list = parse_bypass("*zhihu.com;localhost;*.local;127.*;192.168.*;<local>");
        assert!(bypassed("www.zhihu.com", &list));
        assert!(bypassed("127.0.0.1", &list));
        assert!(bypassed("printer", &list));
        assert!(!bypassed("www.eporner.com", &list));
        assert!(!bypassed("dash-s25-n50-nl-cdn.eporner.com", &list));
    }
}
