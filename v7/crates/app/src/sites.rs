//! Per-site choices, as Media Downloader 6 had them: a site's own save folder (its downloads
//! and videos go there instead of the category's folder), and the sites whose finished
//! downloads don't bring up the Download complete window.
//!
//! A site is written as its address's host (`youtube.com`); it covers its subdomains too
//! (`www.youtube.com`, `m.youtube.com`). The app publishes the settings' lists here
//! ([`publish`]), so the windows that place a new download read them without the settings.

use std::path::PathBuf;
use std::sync::RwLock;

/// The lists as published from the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Lists {
    folders: Vec<(String, String)>,
    quiet: Vec<String>,
}

static LISTS: RwLock<Lists> = RwLock::new(Lists {
    folders: Vec::new(),
    quiet: Vec::new(),
});

/// The settings' lists, for [`folder_for`] and [`quiet`]. Cheap when they are unchanged.
pub fn publish(folders: &[(String, String)], quiet: &[String]) {
    if let Ok(l) = LISTS.read()
        && l.folders == folders
        && l.quiet == quiet
    {
        return;
    }
    if let Ok(mut l) = LISTS.write() {
        l.folders = folders.to_vec();
        l.quiet = quiet.to_vec();
    }
}

/// A site as typed (`https://www.YouTube.com/watch`, `*.youtube.com`, `youtube.com`): its
/// host, lower case, without `www.`.
pub fn normalize(site: &str) -> String {
    let s = site.trim().trim_start_matches("*.").trim_start_matches('.');
    let host = url::Url::parse(s)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| {
            s.split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .split(':')
                .next()
                .unwrap_or_default()
                .to_owned()
        });
    let host = host.to_lowercase();
    host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
}

/// The host of an address, as [`normalize`] has it.
fn host_of(address: &str) -> Option<String> {
    let u = url::Url::parse(address.trim()).ok()?;
    let h = u.host_str()?.to_lowercase();
    Some(h.strip_prefix("www.").map(str::to_owned).unwrap_or(h))
}

/// Whether `host` is `site` or one of its subdomains.
pub fn covers(site: &str, host: &str) -> bool {
    let site = normalize(site);
    !site.is_empty() && (host == site || host.ends_with(&format!(".{site}")))
}

/// The most specific site of `sites` covering any of `addresses` (the page first, then the
/// referer, then the file's own address).
fn best<'a, T>(items: &'a [T], site: impl Fn(&T) -> &str, addresses: &[&str]) -> Option<&'a T> {
    for address in addresses {
        let Some(host) = host_of(address) else {
            continue;
        };
        let found = items
            .iter()
            .filter(|i| covers(site(i), &host))
            .max_by_key(|i| normalize(site(i)).len());
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The site's own folder for a download from these addresses, if one is set.
pub fn folder_for(addresses: &[&str]) -> Option<PathBuf> {
    let l = LISTS.read().ok()?;
    best(&l.folders, |(s, _)| s, addresses)
        .map(|(_, f)| PathBuf::from(f.trim()))
        .filter(|f| !f.as_os_str().is_empty())
}

/// Whether a download from these addresses finishes without the Download complete window.
pub fn quiet(addresses: &[&str]) -> bool {
    LISTS
        .read()
        .is_ok_and(|l| best(&l.quiet, |s| s, addresses).is_some())
}

/// The folders as the Sites window shows them: `site => folder`, a line each.
pub fn folders_text(folders: &[(String, String)]) -> String {
    folders
        .iter()
        .map(|(s, f)| format!("{s} => {f}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The lines typed back: `site => folder` (or `site = folder`, `site, folder`), the last
/// one for a site kept. Lines that don't read are left out.
pub fn parse_folders(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (site, folder) = if let Some(split) = line.split_once("=>") {
            split
        } else if let Some(split) = line.split_once('\t') {
            split
        } else {
            continue;
        };
        let (site, folder) = (normalize(site), folder.trim().trim_matches('"').to_owned());
        if site.is_empty() || folder.is_empty() {
            continue;
        }
        out.retain(|(s, _)| *s != site);
        out.push((site, folder));
    }
    out
}

/// The quiet sites as the Sites window shows them, a line each.
pub fn quiet_text(quiet: &[String]) -> String {
    quiet.join("\n")
}

/// The sites typed back: by lines, commas or spaces, each once.
pub fn parse_quiet(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let s = normalize(s);
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_cover_their_subdomains() {
        assert!(covers("youtube.com", "m.youtube.com"));
        assert!(covers("www.youtube.com", "youtube.com"));
        assert!(covers("https://www.pornhub.com/view", "pornhub.com"));
        assert!(!covers("tube.com", "youtube.com"));
        assert!(!covers("", "youtube.com"));
    }

    #[test]
    fn folders_read_as_version_6_wrote_them() {
        let got = parse_folders(
            "hv-h.phncdn.com => H:\\video\\trans\nxhamster.desi => H:\\a\nxhamster.desi => H:\\b\n\nbad line\nwww.youtube.com => H:/video",
        );
        assert_eq!(
            got,
            vec![
                ("hv-h.phncdn.com".into(), "H:\\video\\trans".into()),
                ("xhamster.desi".into(), "H:\\b".into()),
                ("youtube.com".into(), "H:/video".into()),
            ]
        );
        assert_eq!(parse_folders(&folders_text(&got)), got);
    }

    #[test]
    fn quiet_sites_read_from_commas_and_lines() {
        assert_eq!(
            parse_quiet("pornhub.com, xvideos.com\nwww.eporner.com pornhub.com"),
            vec!["pornhub.com", "xvideos.com", "eporner.com"]
        );
    }

    #[test]
    fn the_most_specific_site_and_the_page_first() {
        let items = vec![
            ("example.com".to_owned(), "A".to_owned()),
            ("cdn.example.com".to_owned(), "B".to_owned()),
            ("youtube.com".to_owned(), "Y".to_owned()),
        ];
        let f = |a: &[&str]| best(&items, |(s, _)| s, a).map(|(_, f)| f.clone());
        assert_eq!(f(&["https://x.cdn.example.com/f"]).as_deref(), Some("B"));
        assert_eq!(f(&["https://www.example.com/"]).as_deref(), Some("A"));
        assert_eq!(
            f(&["https://www.youtube.com/watch?v=1", "https://cdn.example.com/f"]).as_deref(),
            Some("Y")
        );
        assert_eq!(f(&["not an address", "https://cdn.example.com/f"]).as_deref(), Some("B"));
        assert_eq!(f(&["https://other.org/"]), None);
    }
}
