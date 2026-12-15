//! Updates: the newest release on GitHub; its installer is taken only when SHA256SUMS.txt is
//! signed by our release key and lists the installer's own hash.

use std::sync::{Arc, Mutex};

use crate::engine::tools;

const REPO: &str = "umar-vai/Media-Downloader";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { version: String, setup: String, sums: String, sig: String, notes: String },
    Downloading(String),
    Failed(String),
    Installing,
}

pub struct Updater {
    pub auto: bool,
    pub state: Arc<Mutex<State>>,
    ctx: egui::Context,
    /// When the next automatic check is due (the Updates button stays current).
    next: std::time::Instant,
}

/// Automatic checks: the first soon after start, then every few hours while the app runs.
const FIRST_CHECK: std::time::Duration = std::time::Duration::from_secs(15);
const EVERY: std::time::Duration = std::time::Duration::from_secs(4 * 3600);

/// "7.1.2" > "7.1.0"; "v7.1" == "7.1.0".
pub fn newer(theirs: &str, ours: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches(['v', 'V']).split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (mut a, mut b) = (parse(theirs), parse(ours));
    a.resize(3, 0);
    b.resize(3, 0);
    a > b
}

impl Updater {
    pub fn new(auto: bool, ctx: egui::Context) -> Self {
        Updater { auto, state: Default::default(), ctx, next: std::time::Instant::now() + FIRST_CHECK }
    }

    /// Called every frame: an automatic check when one is due (never over a download of the
    /// update, and never again once a new version was found).
    pub fn tick(&mut self) {
        let now = std::time::Instant::now();
        if !self.auto || now < self.next {
            return;
        }
        self.next = now + EVERY;
        if matches!(self.get(), State::Idle | State::UpToDate | State::Failed(_)) {
            let _ = std::fs::write(crate::paths::data_dir().join("update-checked"), crate::util::now().to_string());
            let quiet = matches!(self.get(), State::Idle);
            self.check_after(std::time::Duration::ZERO);
            // A failed automatic check stays quiet: the button just says "Updates".
            let state = self.state.clone();
            let ctx = self.ctx.clone();
            if quiet {
                std::thread::spawn(move || {
                    for _ in 0..120 {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                        let mut s = state.lock().unwrap();
                        match &*s {
                            State::Checking => continue,
                            State::Failed(_) => *s = State::Idle,
                            _ => {}
                        }
                        break;
                    }
                    ctx.request_repaint();
                });
            }
        }
    }

    pub fn get(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn available(&self) -> Option<String> {
        match self.get() {
            State::Available { version, .. } => Some(version),
            _ => None,
        }
    }

    pub fn check(&self, _asked: bool) {
        self.check_after(std::time::Duration::ZERO);
    }

    fn check_after(&self, wait: std::time::Duration) {
        if matches!(self.get(), State::Checking | State::Downloading(_) | State::Installing) {
            return;
        }
        let state = self.state.clone();
        let ctx = self.ctx.clone();
        if wait.is_zero() {
            *state.lock().unwrap() = State::Checking;
        }
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            let s = match latest() {
                Ok(s) => s,
                Err(e) => State::Failed(e),
            };
            *state.lock().unwrap() = s;
            ctx.request_repaint();
        });
    }

    /// Download, check and run the installer (it closes the app and starts it again).
    pub fn install(&self) {
        let State::Available { version, setup, sums, sig, .. } = self.get() else { return };
        let state = self.state.clone();
        let ctx = self.ctx.clone();
        *state.lock().unwrap() = State::Downloading(format!("Downloading {version}..."));
        std::thread::spawn(move || {
            let r = (|| -> Result<(), String> {
                let dir = std::env::temp_dir().join("mediadownloader-update");
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let sums_file = dir.join("SHA256SUMS.txt");
                let sig_file = dir.join("SHA256SUMS.txt.sig");
                tools::fetch(&sums, &sums_file)?;
                tools::fetch(&sig, &sig_file)?;
                let sums_bytes = std::fs::read(&sums_file).map_err(|e| e.to_string())?;
                let sig_bytes = std::fs::read(&sig_file).map_err(|e| e.to_string())?;
                if !crate::openpgp::verify(crate::openpgp::RELEASE_KEY, &sums_bytes, &sig_bytes) {
                    return Err("The update isn't signed by Media Downloader's key: not installed.".into());
                }
                let name = setup.rsplit('/').next().unwrap_or("setup.exe").to_string();
                let want = String::from_utf8_lossy(&sums_bytes)
                    .lines()
                    .find_map(|l| {
                        let mut it = l.split_whitespace();
                        let hash = it.next()?;
                        let file = it.next()?.trim_start_matches('*');
                        (file == name).then(|| hash.to_lowercase())
                    })
                    .ok_or("The signed list doesn't name the installer.")?;
                let exe = dir.join(&name);
                tools::fetch(&setup, &exe)?;
                if tools::sha256_file(&exe)? != want {
                    return Err("The installer's download is damaged: not installed.".into());
                }
                *state.lock().unwrap() = State::Installing;
                std::process::Command::new(&exe)
                    .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/relaunch=1"])
                    .spawn()
                    .map_err(|e| e.to_string())?;
                Ok(())
            })();
            if let Err(e) = r {
                *state.lock().unwrap() = State::Failed(e);
            }
            ctx.request_repaint();
        });
    }
}

fn latest() -> Result<State, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = crate::engine::http::agent()
        .get(&url)
        .set("User-Agent", "MediaDownloader-updater")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))?;
    let v: serde_json::Value = serde_json::from_reader(resp.into_reader()).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    if !newer(&tag, crate::VERSION) {
        return Ok(State::UpToDate);
    }
    let version = tag.trim_start_matches('v').to_string();
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(String::from)
    };
    let setup_name = format!("MediaDownloader-{version}-setup.exe");
    let (Some(setup), Some(sums), Some(sig)) = (find(&setup_name), find("SHA256SUMS.txt"), find("SHA256SUMS.txt.sig")) else {
        return Err(format!("Release {version} has no signed installer yet."));
    };
    let notes = v["body"].as_str().unwrap_or("").chars().take(1500).collect();
    Ok(State::Available { version, setup, sums, sig, notes })
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_compare() {
        assert!(super::newer("v7.1.1", "7.1.0"));
        assert!(super::newer("7.2", "7.1.9"));
        assert!(!super::newer("v7.1", "7.1.0"));
        assert!(!super::newer("7.0.1", "7.1.0"));
    }
}
