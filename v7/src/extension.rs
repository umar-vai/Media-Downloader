//! The browser extension (version 6's, with the Download button on every video), kept in a
//! folder Chrome, Edge or Brave can load ("Load unpacked").

const FILES: [(&str, &[u8]); 8] = [
    ("manifest.json", include_bytes!("../extension/manifest.json")),
    ("background.js", include_bytes!("../extension/background.js")),
    ("content.js", include_bytes!("../extension/content.js")),
    ("popup.html", include_bytes!("../extension/popup.html")),
    ("popup.js", include_bytes!("../extension/popup.js")),
    ("options.html", include_bytes!("../extension/options.html")),
    ("options.js", include_bytes!("../extension/options.js")),
    ("icon.png", include_bytes!("../extension/icon.png")),
];

/// Write the extension's files where they are missing or older.
pub fn refresh_folder(_token: &str) {
    let dir = crate::paths::extension_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    for (name, bytes) in FILES {
        let p = dir.join(name);
        if std::fs::read(&p).ok().as_deref() != Some(bytes) {
            let _ = std::fs::write(&p, bytes);
        }
    }
}
