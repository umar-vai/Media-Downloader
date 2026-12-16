//! The local address the browser extension talks to (127.0.0.1, ports 47720-47729), as in
//! version 6: /ping, /pair (extensions only), and with the token /download, /analyze, /hello.
//! A second start of the app asks the first one to show itself through /show.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub const PORTS: std::ops::Range<u16> = 47720..47730;
const MAX_BODY: usize = 1024 * 1024;
const EXTENSION_ORIGINS: [&str; 4] = ["chrome-extension://", "moz-extension://", "edge-extension://", "extension://"];

pub enum Event {
    /// A link from the browser (its JSON as the extension sent it).
    Download(serde_json::Value),
    /// Bring the window to the front (a second start), with links given on its command line.
    Show(Vec<String>),
    /// Save and quit (the installer, before it replaces the program: `/exit`).
    Quit,
}

pub struct Server {
    pub port: u16,
    /// When the extension last talked to the app (unix seconds).
    pub seen: Arc<AtomicI64>,
    pub capture: Arc<AtomicBool>,
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn origin(&self) -> &str {
        self.header("Origin").unwrap_or("")
    }
    fn origin_ok(&self) -> bool {
        let o = self.origin();
        o.is_empty() || EXTENSION_ORIGINS.iter().any(|p| o.starts_with(p))
    }
    fn from_extension(&self) -> bool {
        EXTENSION_ORIGINS.iter().any(|p| self.origin().starts_with(p))
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut r = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut it = line.split_whitespace();
    let method = it.next()?.to_string();
    let path = it.next()?.split('?').next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
        if headers.len() > 100 {
            return None;
        }
    }
    let len: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return None;
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(Request { method, path, headers, body })
}

fn respond(stream: &mut TcpStream, req: &Request, status: u16, body: &serde_json::Value) {
    let text = body.to_string();
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nServer: MediaDownloader\r\nContent-Type: application/json\r\n");
    if !req.origin().is_empty() && req.origin_ok() {
        head.push_str(&format!("Access-Control-Allow-Origin: {}\r\nVary: Origin\r\n", req.origin()));
        if req.method == "OPTIONS" {
            head.push_str("Access-Control-Allow-Headers: Content-Type, X-MD-Token\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\n");
            // Chromium's check before a request to this computer (local network access).
            if req.header("Access-Control-Request-Private-Network").is_some() {
                head.push_str("Access-Control-Allow-Private-Network: true\r\n");
            }
        }
    }
    let body = if status == 204 { String::new() } else { text };
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

/// Bind the first free port and serve. `events` reach the app; `wake` repaints it.
pub fn start(
    token: String,
    capture: bool,
    events: mpsc::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Option<Server> {
    let (listener, port) = PORTS.clone().find_map(|p| bind(p).map(|l| (l, p)))?;
    let seen = Arc::new(AtomicI64::new(0));
    let capture = Arc::new(AtomicBool::new(capture));
    let server = Server { port, seen: seen.clone(), capture: capture.clone() };
    let token = Arc::new(token);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (token, events, wake, seen, capture) = (token.clone(), events.clone(), wake.clone(), seen.clone(), capture.clone());
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
                if let Some(req) = read_request(&mut stream) {
                    handle(&mut stream, req, &token, &events, &*wake, &seen, &capture);
                }
            });
        }
    });
    Some(server)
}

#[cfg(windows)]
fn bind(port: u16) -> Option<TcpListener> {
    // Never share a port with another program (SO_EXCLUSIVEADDRUSE).
    use std::os::windows::io::FromRawSocket;
    use windows_sys::Win32::Networking::WinSock as ws;
    unsafe {
        let mut data: ws::WSADATA = std::mem::zeroed();
        ws::WSAStartup(0x0202, &mut data);
        let s = ws::socket(ws::AF_INET as i32, ws::SOCK_STREAM, ws::IPPROTO_TCP);
        if s == ws::INVALID_SOCKET {
            return TcpListener::bind(("127.0.0.1", port)).ok();
        }
        let one: i32 = 1;
        ws::setsockopt(s, ws::SOL_SOCKET as i32, ws::SO_EXCLUSIVEADDRUSE, &one as *const i32 as *const u8, 4);
        let mut addr: ws::SOCKADDR_IN = std::mem::zeroed();
        addr.sin_family = ws::AF_INET;
        addr.sin_port = port.to_be();
        addr.sin_addr.S_un.S_addr = u32::from_ne_bytes([127, 0, 0, 1]);
        if ws::bind(s, &addr as *const _ as *const ws::SOCKADDR, std::mem::size_of::<ws::SOCKADDR_IN>() as i32) != 0
            || ws::listen(s, 64) != 0
        {
            ws::closesocket(s);
            return None;
        }
        Some(TcpListener::from_raw_socket(s as u64))
    }
}

#[cfg(not(windows))]
fn bind(port: u16) -> Option<TcpListener> {
    TcpListener::bind(("127.0.0.1", port)).ok()
}

fn handle(
    stream: &mut TcpStream,
    req: Request,
    token: &str,
    events: &mpsc::Sender<Event>,
    wake: &(dyn Fn() + Send + Sync),
    seen: &AtomicI64,
    capture: &AtomicBool,
) {
    use serde_json::json;
    if !req.origin_ok() {
        return respond(stream, &req, 403, &json!({"ok": false, "error": "forbidden"}));
    }
    if req.method == "OPTIONS" {
        return respond(stream, &req, 204, &json!({}));
    }
    let now = crate::util::now();
    // Chromium leaves Origin out of an extension's GET to a site it has host permission for, and
    // always sends it with a POST: the extension (2.11.2 and later) pings and pairs with POST, so
    // the app knows it is the extension. GET still answers (older extensions, a quick check).
    let simple = req.path == "/ping" || req.path == "/pair";
    if req.method == "GET" || (req.method == "POST" && simple) {
        match req.path.as_str() {
            "/ping" => {
                if req.from_extension() {
                    seen.store(now, Ordering::SeqCst);
                }
                respond(stream, &req, 200, &json!({"ok": true, "app": "Media Downloader", "version": crate::VERSION, "capture": capture.load(Ordering::SeqCst)}))
            }
            "/pair" => {
                // Only a browser extension can read the token: web pages can't fake Origin.
                if !req.from_extension() {
                    return respond(stream, &req, 403, &json!({"ok": false, "error": "forbidden"}));
                }
                seen.store(now, Ordering::SeqCst);
                respond(stream, &req, 200, &json!({"ok": true, "token": token}))
            }
            _ => respond(stream, &req, 404, &json!({"ok": false, "error": "not found"})),
        }
        return;
    }
    if req.method != "POST" {
        return respond(stream, &req, 404, &json!({"ok": false}));
    }
    if req.path == "/show" && req.origin().is_empty() {
        // A second start of the app (same user, same computer).
        let data: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        if data.get("exit").and_then(|e| e.as_bool()) == Some(true) {
            let _ = events.send(Event::Quit);
            wake();
            return respond(stream, &req, 200, &json!({"ok": true}));
        }
        let links = data
            .get("links")
            .and_then(|l| l.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        // A second start (the pinned taskbar icon, the Start menu): the window comes back at
        // once, also while the app's window is in the tray.
        #[cfg(windows)]
        crate::win::show_main();
        let _ = events.send(Event::Show(links));
        wake();
        return respond(stream, &req, 200, &json!({"ok": true}));
    }
    if !["/download", "/hello", "/analyze", "/resolved"].contains(&req.path.as_str()) {
        return respond(stream, &req, 404, &json!({"ok": false, "error": "not found"}));
    }
    let supplied = req.header("X-MD-Token").unwrap_or("");
    if token.is_empty() || !constant_eq(supplied.as_bytes(), token.as_bytes()) {
        return respond(stream, &req, 401, &json!({"ok": false, "error": "bad token"}));
    }
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
        return respond(stream, &req, 400, &json!({"ok": false, "error": "bad json"}));
    };
    seen.store(now, Ordering::SeqCst);
    match req.path.as_str() {
        "/hello" => respond(stream, &req, 200, &json!({"ok": true, "version": crate::VERSION})),
        "/resolved" => respond(stream, &req, 404, &json!({"ok": false})),
        _ => {
            let url = data.get("url").and_then(|u| u.as_str()).unwrap_or("").trim().to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return respond(stream, &req, 400, &json!({"ok": false, "error": "bad url"}));
            }
            if req.path == "/analyze" {
                let answer = analyze(&data, &url);
                return respond(stream, &req, 200, &answer);
            }
            let _ = events.send(Event::Download(data));
            wake();
            respond(stream, &req, 200, &json!({"ok": true}))
        }
    }
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// "Which qualities does this video have?" from the video button's menu, with the browser's
/// cookies (signed-in Instagram and Facebook posts work).
fn analyze(data: &serde_json::Value, url: &str) -> serde_json::Value {
    use serde_json::json;
    let mut item = crate::model::Item::default();
    item.page_url = data.get("pageUrl").and_then(|u| u.as_str()).unwrap_or("").to_string();
    if let Some(c) = data.get("cookies").and_then(|c| c.as_array()) {
        if let Some(f) = crate::engine::write_cookie_file(c) {
            item.cookie_file = f.display().to_string();
        }
    }
    let result = crate::engine::ytdlp::analyze(&item, url);
    if !item.cookie_file.is_empty() {
        let _ = std::fs::remove_file(&item.cookie_file);
    }
    match result {
        Ok(info) => json!({
            "ok": true,
            "title": info.title,
            "duration": info.duration,
            "platform": info.extractor,
            "qualities": info.heights.iter().map(|h| format!("{h}p")).collect::<Vec<_>>(),
        }),
        Err(e) => json!({"ok": false, "error": e.chars().take(240).collect::<String>()}),
    }
}

/// A running copy of the app: ask it to show itself (and take `links`). True when it answered.
pub fn ask_running(links: &[String]) -> bool {
    tell_running(serde_json::json!({ "links": links }))
}

/// Ask the running copy to save and quit.
pub fn ask_exit() -> bool {
    tell_running(serde_json::json!({ "exit": true }))
}

fn tell_running(body: serde_json::Value) -> bool {
    let body = body.to_string();
    for port in PORTS {
        let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else {
            continue;
        };
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let msg = format!(
            "POST /show HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if s.write_all(msg.as_bytes()).is_err() {
            continue;
        }
        let mut answer = String::new();
        let _ = s.read_to_string(&mut answer);
        if answer.starts_with("HTTP/1.1 200") && answer.contains("\"ok\":true") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(port: u16, raw: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    /// What a Chromium extension really sends: no Origin on a GET (host permission), its Origin on a
    /// POST. Pairing and "Browser connected" must work from the POSTs.
    #[test]
    fn extension_pairs_and_is_seen_with_post() {
        let (tx, _rx) = mpsc::channel();
        let server = start("secret-token".into(), true, tx, Arc::new(|| {})).expect("a free port");
        let ext = "Origin: chrome-extension://pmlbglemcalfdbdkconlanhmijiolccd\r\n";

        // A GET without Origin (what Chromium sends): answered, but neither token nor "seen".
        let got = send(server.port, "GET /pair HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(got.starts_with("HTTP/1.1 403"), "{got}");
        let got = send(server.port, "GET /ping HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(got.contains("\"app\":\"Media Downloader\""), "{got}");
        assert_eq!(server.seen.load(Ordering::SeqCst), 0);

        // POST with the extension's Origin: pinged (seen) and paired.
        let got = send(server.port, &format!("POST /ping HTTP/1.1\r\nHost: x\r\n{ext}Content-Length: 0\r\n\r\n"));
        assert!(got.contains("\"app\":\"Media Downloader\""), "{got}");
        assert!(server.seen.load(Ordering::SeqCst) > 0);
        let got = send(server.port, &format!("POST /pair HTTP/1.1\r\nHost: x\r\n{ext}Content-Length: 0\r\n\r\n"));
        assert!(got.contains("\"token\":\"secret-token\""), "{got}");

        // A web page can't pair: its Origin is refused.
        let got = send(server.port, "POST /pair HTTP/1.1\r\nHost: x\r\nOrigin: https://evil.example\r\nContent-Length: 0\r\n\r\n");
        assert!(got.starts_with("HTTP/1.1 403"), "{got}");

        // With the token, the extension's requests go through.
        let body = "{\"browser\":\"test\"}";
        let got = send(server.port, &format!(
            "POST /hello HTTP/1.1\r\nHost: x\r\n{ext}X-MD-Token: secret-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    }
}
