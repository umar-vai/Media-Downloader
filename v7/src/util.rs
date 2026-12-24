//! Small helpers: sizes, times, file names, a log.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn random_hex(bytes: usize) -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    while out.len() < bytes * 2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_usize(out.len());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(bytes * 2);
    out
}

/// Write a file through a temporary one, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// "12.4 MB", as IDM writes sizes.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} Bytes")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.2} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

pub fn rate(bps: f64) -> String {
    if bps <= 0.0 {
        return String::new();
    }
    format!("{}/sec", size(bps as u64))
}

/// "1 min 05 sec", "2 hr 3 min".
pub fn duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return String::new();
    }
    let s = secs.round() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h} hr {m:02} min")
    } else if m > 0 {
        format!("{m} min {s:02} sec")
    } else {
        format!("{s} sec")
    }
}

/// Thousands with commas: 12,345,678.
/// "1 download", "2 downloads", "1,284 downloads".
pub fn count(n: usize, one: &str) -> String {
    format!("{} {one}{}", integer(n as u64), if n == 1 { "" } else { "s" })
}

pub fn integer(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn date(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    #[cfg(windows)]
    {
        crate::win::local_date(unix)
    }
    #[cfg(not(windows))]
    {
        unix.to_string()
    }
}

/// The longest name given to a file, in UTF-16 units as Windows counts them (an emoji is two).
/// Windows stops at 255: the rest is room for " (2)", ".mdpart" and yt-dlp's own endings.
const NAME_MAX: usize = 200;

/// The start of `s` that fits in `max` UTF-16 units, without a trailing dot or space.
fn cut(s: &str, max: usize) -> &str {
    let mut units = 0;
    let end = s.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > max
    });
    s[..end.map_or(s.len(), |(i, _)| i)].trim_end_matches(['.', ' '])
}

/// A file name Windows accepts: no reserved characters, no trailing dots or spaces, not too
/// long (the end is cut, but not the extension).
pub fn clean_filename(name: &str, fallback: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '_' } else { c })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = out.trim_end_matches(['.', ' ']).trim().to_string();
    let out = match out.rsplit_once('.') {
        _ if out.encode_utf16().count() <= NAME_MAX => out,
        Some((stem, ext)) if (1..=10).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) => {
            format!("{}.{ext}", cut(stem, NAME_MAX - 1 - ext.len()))
        }
        _ => cut(&out, NAME_MAX).to_string(),
    };
    let stem = out.split('.').next().unwrap_or("").to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "LPT1", "LPT2"];
    if out.is_empty() || reserved.contains(&stem.as_str()) {
        fallback.to_string()
    } else {
        out
    }
}

/// The last part of a link's path, decoded ("file.zip").
pub fn name_from_url(url: &str) -> String {
    let Ok(u) = url::Url::parse(url) else {
        return String::new();
    };
    let last = u.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    let decoded = percent_decode(last);
    clean_filename(&decoded, "")
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The extension of a name, lower case with its dot (".zip"), or "".
pub fn ext_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .filter(|e| e.len() <= 6)
        .unwrap_or_default()
}

/// `name` in `dir`, or "name (2).ext" when taken (by a file or by `taken`).
pub fn available_name(dir: &Path, name: &str, taken: &dyn Fn(&Path) -> bool) -> String {
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut candidate = name.to_string();
    let mut n = 2;
    loop {
        let full = dir.join(&candidate);
        let part = dir.join(format!("{candidate}.mdpart"));
        if !full.exists() && !part.exists() && !taken(&full) {
            return candidate;
        }
        // The number has to fit too: a name cut again later would lose it.
        let number = format!(" ({n})");
        candidate = format!("{}{number}{ext}", cut(&stem, NAME_MAX - number.len()));
        n += 1;
    }
}

/// A finished file of this download already in `dir`: for a file, the same name; for a video
/// or its sound, the same name with any video (or audio) extension, as the extension the
/// engine picks (.mp4, .mkv, .webm...) is not known before. Empty and part files don't count.
pub fn saved_already(dir: &Path, name: &str, file: bool, audio: bool) -> Option<PathBuf> {
    let name = clean_filename(name, "");
    if name.is_empty() {
        return None;
    }
    let found = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0);
    if file {
        let p = dir.join(&name);
        return found(&p).then_some(p);
    }
    const V: &[&str] = &["mp4", "mkv", "webm", "avi", "mov", "m4v", "flv", "wmv", "ts", "3gp", "mpg", "mpeg", "ogv"];
    const A: &[&str] = &["mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "wma"];
    let exts = if audio { A } else { V };
    // "Episode 1.mp4" typed with its extension: the name without it.
    let lower = name.to_lowercase();
    let stem = match lower.rsplit_once('.') {
        Some((s, e)) if exts.contains(&e) || V.contains(&e) || A.contains(&e) => s.to_string(),
        _ => lower,
    };
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let Some((s, ext)) = n.rsplit_once('.') else { continue };
        if s == stem && exts.contains(&ext) && found(&e.path()) {
            return Some(e.path());
        }
    }
    None
}

/// IDM's file type categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Compressed,
    Documents,
    Music,
    Programs,
    Video,
    Other,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Compressed,
        Category::Documents,
        Category::Music,
        Category::Programs,
        Category::Video,
        Category::Other,
    ];

    pub fn of(name: &str) -> Category {
        let e = ext_of(name);
        let e = e.trim_start_matches('.');
        const C: &[&str] = &["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso", "arj", "lzh", "cab", "zst"];
        const D: &[&str] = &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "rtf", "epub", "odt", "csv", "md"];
        const M: &[&str] = &["mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "wma", "aif", "ra"];
        const P: &[&str] = &["exe", "msi", "msix", "apk", "appx", "bat", "dmg", "deb", "rpm", "jar"];
        const V: &[&str] = &["mp4", "mkv", "webm", "avi", "mov", "m4v", "flv", "wmv", "ts", "3gp", "mpg", "mpeg", "ogv"];
        if C.contains(&e) {
            Category::Compressed
        } else if D.contains(&e) {
            Category::Documents
        } else if M.contains(&e) {
            Category::Music
        } else if P.contains(&e) {
            Category::Programs
        } else if V.contains(&e) {
            Category::Video
        } else {
            Category::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Category::Compressed => "Compressed",
            Category::Documents => "Documents",
            Category::Music => "Music",
            Category::Programs => "Programs",
            Category::Video => "Video",
            Category::Other => "General",
        }
    }
}

// ---- Log ------------------------------------------------------------------------------------

pub fn log(line: &str) {
    let file = crate::paths::logs_dir().join("app.log");
    if std::fs::metadata(&file).map(|m| m.len() > 2_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&file, file.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{} {line}", now());
    }
}

pub fn exists_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = dir.join(name);
    p.is_file().then_some(p)
}

/// The file that is really there for `path`: itself, or (a video site's download whose
/// extension was chosen by yt-dlp: "Title" → "Title.mp4") the newest file in its folder named
/// `path`'s name plus an extension.
pub fn existing_file(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let dir = path.parent()?;
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let Some(rest) = n.strip_prefix(&name).or_else(|| n.strip_prefix(&stem)) else { continue };
        // Only "<name>.<ext>": not "<name> (2).mp4" or a part file.
        let ext = rest.strip_prefix('.').unwrap_or("");
        if ext.is_empty() || ext.contains(['.', ' ']) || ["part", "ytdl", "tmp", "mdpart"].contains(&ext) {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let t = meta.modified().unwrap_or(UNIX_EPOCH);
        if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
            best = Some((t, e.path()));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_filename("a/b:c?.mp4 ", "x"), "a_b_c_.mp4");
        assert_eq!(clean_filename("CON", "x"), "x");
        assert_eq!(name_from_url("https://h.com/dir/My%20File.zip?x=1"), "My File.zip");
    }

    #[test]
    fn a_long_name_is_cut_before_its_extension() {
        let units = |s: &str| s.encode_utf16().count();
        // Plain, Bangla (3 bytes a letter) and emoji (two UTF-16 units each).
        for letter in ["a", "ক", "😀"] {
            let n = clean_filename(&format!("{}.zip", letter.repeat(300)), "x");
            assert!(n.ends_with(&format!("{letter}.zip")), "{n}");
            assert!(units(&n) <= 200, "{} units: {n}", units(&n));
        }
        let n = name_from_url(&format!("https://h.com/{}.pdf?x=1", "b".repeat(300)));
        assert!(n.ends_with("b.pdf"), "{n}");
        // Cut at a space: none is left before the extension, or at the end without one.
        let long = format!("{} {}", "c".repeat(195), "d".repeat(100));
        assert_eq!(clean_filename(&format!("{long}.zip"), "x"), format!("{}.zip", "c".repeat(195)));
        let long = format!("{} {}", "c".repeat(199), "d".repeat(100));
        assert_eq!(clean_filename(&long, "x"), "c".repeat(199));
        // A name that fits is left as it is.
        let fits = format!("{}.zip", "e".repeat(196));
        assert_eq!(clean_filename(&fits, "x"), fits);
    }

    #[test]
    fn a_second_long_name_keeps_its_number() {
        let dir = std::env::temp_dir();
        let first = format!("{}.mp4", "a".repeat(200));
        let second = available_name(&dir, &first, &|p| p == dir.join(&first));
        assert!(second.ends_with("a (2).mp4"), "{second}");
        // yt-dlp's name is made from it again, without the extension.
        let stem = second.strip_suffix(".mp4").unwrap();
        assert_eq!(clean_filename(stem, "x"), stem);
    }

    #[test]
    fn a_cleaned_long_name_can_be_made_on_disk() {
        let dir = std::env::temp_dir().join(format!("md-long-{}", random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        for letter in ["a", "ক", "😀"] {
            let n = clean_filename(&format!("{}.zip", letter.repeat(300)), "x");
            let made = std::fs::write(dir.join(format!("{n}.mdpart")), b"x");
            assert!(made.is_ok(), "{letter}: {made:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sizes_read_like_idm() {
        assert_eq!(size(1536), "1.50 KB");
        assert_eq!(integer(1234567), "1,234,567");
        assert_eq!(duration(65.0), "1 min 05 sec");
    }
}

/// "Recording 2026-12-15 14-05-09": a name from the local time.
pub fn local_stamp(prefix: &str) -> String {
    #[cfg(windows)]
    unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        format!("{prefix} {}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
    #[cfg(not(windows))]
    {
        format!("{prefix} {}", now())
    }
}

#[cfg(test)]
mod file_tests {
    #[test]
    fn existing_file_finds_the_extension_ytdlp_chose() {
        let dir = std::env::temp_dir().join(format!("md-existing-{}", super::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("My Video.mp4"), b"x").unwrap();
        std::fs::write(dir.join("My Video.mp4.part"), b"x").unwrap();
        assert_eq!(super::existing_file(&dir.join("My Video")), Some(dir.join("My Video.mp4")));
        assert_eq!(super::existing_file(&dir.join("My Video.mp4")), Some(dir.join("My Video.mp4")));
        assert_eq!(super::existing_file(&dir.join("Other")), None);
        // Already downloaded: the same name with the extension the engine chose, any case.
        assert_eq!(super::saved_already(&dir, "my video", false, false), Some(dir.join("My Video.mp4")));
        assert_eq!(super::saved_already(&dir, "My Video.mp4", false, false), Some(dir.join("My Video.mp4")));
        assert_eq!(super::saved_already(&dir, "My Video", false, true), None);
        assert_eq!(super::saved_already(&dir, "My Video (2)", false, false), None);
        assert_eq!(super::saved_already(&dir, "My Video.mp4", true, false), Some(dir.join("My Video.mp4")));
        assert_eq!(super::saved_already(&dir, "My Video", true, false), None);
        std::fs::write(dir.join("Empty.mp4"), b"").unwrap();
        assert_eq!(super::saved_already(&dir, "Empty", false, false), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
