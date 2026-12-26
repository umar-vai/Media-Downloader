//! The app: the download list and its running downloads, the links that come in (browser,
//! Add URL, batch, a second start), and the windows that are open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::engine::{self, Job};
use crate::model::{Item, Kind, List, Status};
use crate::server::{self, Event};
use crate::settings::{self, Settings};
use crate::ui;
use crate::util;

/// A link to download, before its "Download file info" window.
#[derive(Clone, Debug, Default)]
pub struct NewDownload {
    pub url: String,
    pub page_url: String,
    pub referer: String,
    pub headers: Vec<(String, String)>,
    pub cookie_file: String,
    pub name: String,
    pub name_guessed: bool,
    pub kind: Kind,
    pub mode: String,
    pub quality: String,
    pub audio_format: String,
    pub size: Option<u64>,
    pub fallback_url: String,
    /// Added with others (a batch): no window, straight into the list.
    pub batch: String,
    /// Again, though it was downloaded before.
    pub again: bool,
    /// Chosen already (Add URL's Analyze): straight into the list, no "Download file info".
    pub quick: bool,
    /// The video's picture from its site (the preview pane).
    pub thumbnail: String,
    /// A `Pair` download's sound track.
    pub audio_url: String,
}

impl NewDownload {
    fn same(&self) -> crate::model::Same<'_> {
        crate::model::Same { url: &self.url, page_url: &self.page_url, kind: &self.kind, mode: &self.mode, name: &self.name }
    }
}

pub struct App {
    pub settings: Settings,
    pub list: List,
    pub jobs: HashMap<u64, Job>,
    events: mpsc::Receiver<Event>,
    events_tx: mpsc::Sender<Event>,
    #[cfg(windows)]
    tray: mpsc::Receiver<crate::win::TrayEvent>,
    pub server: Option<server::Server>,
    pub main: ui::mainwin::MainState,
    pub add_url: Option<ui::addurl::AddUrl>,
    pub file_infos: Vec<ui::fileinfo::FileInfo>,
    pub progress: HashMap<u64, ui::progress::ProgressWin>,
    /// Failed downloads that start again by themselves: when, which try that is, and how much
    /// was downloaded when it failed (a try that got further counts from the first again).
    retry: HashMap<u64, (Instant, u32, u64)>,
    pub completes: Vec<ui::complete::Complete>,
    pub options: Option<ui::options::Options>,
    pub batch: Option<ui::batch::Batch>,
    pub asks: Vec<ui::ask::Ask>,
    /// A window to bring to the front (its key), when the same thing is asked for again.
    raise: Option<String>,
    pub screen_recorder: Option<crate::rec::screenwin::ScreenRecorder>,
    pub audio_recorder: Option<crate::rec::audiowin::AudioRecorder>,
    pub editor: Option<crate::rec::editorwin::MediaEditor>,
    pub browser_help: Option<ui::browser::BrowserHelp>,
    pub about: bool,
    pub properties: Option<ui::properties::Properties>,
    pub update: crate::update::Updater,
    pub glides: HashMap<u64, crate::glide::Glide>,
    pub snoozed_until_restart: bool,
    dirty: bool,
    last_save: Instant,
    pub hidden: bool,
    hidden_at: Instant,
    pub quitting: bool,
    started: bool,
    frames: u64,
    start_hidden: bool,
    pending_links: Vec<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool, links: Vec<String>) -> Self {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    crate::win::set_main_window(w.hwnd.get());
                }
            }
        }
        ui::theme::fonts(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let settings = Settings::load();
        ui::theme::set(&cc.egui_ctx, &settings.theme);
        let list = List::load();
        let (tx, rx) = mpsc::channel();
        let wake_ctx = cc.egui_ctx.clone();
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || wake_ctx.request_repaint());
        let server = server::start(settings.extension_token.clone(), settings.extension_capture, tx.clone(), wake);
        #[cfg(windows)]
        let tray = {
            let (ttx, trx) = mpsc::channel();
            let c = cc.egui_ctx.clone();
            crate::win::start_tray(ttx, move || c.request_repaint());
            trx
        };
        // Helpers kept fresh in the background.
        std::thread::spawn(|| {
            engine::tools::prepare_ytdlp();
            std::thread::sleep(Duration::from_secs(20));
            engine::tools::update_ytdlp_if_old();
        });
        let update = crate::update::Updater::new(settings.auto_check_updates, cc.egui_ctx.clone());
        crate::extension::refresh_folder(&settings.extension_token);
        App {
            settings,
            list,
            jobs: HashMap::new(),
            events: rx,
            events_tx: tx,
            #[cfg(windows)]
            tray,
            server,
            main: Default::default(),
            add_url: None,
            file_infos: Vec::new(),
            progress: HashMap::new(),
            retry: HashMap::new(),
            completes: Vec::new(),
            options: None,
            batch: None,
            asks: Vec::new(),
            raise: None,
            screen_recorder: None,
            audio_recorder: None,
            editor: None,
            browser_help: None,
            about: false,
            properties: None,
            update,
            glides: HashMap::new(),
            snoozed_until_restart: false,
            dirty: false,
            last_save: Instant::now(),
            hidden: false,
            hidden_at: Instant::now(),
            quitting: false,
            started: false,
            frames: 0,
            start_hidden,
            pending_links: links,
        }
    }

    pub fn changed(&mut self) {
        self.dirty = true;
    }

    // ---- Links coming in --------------------------------------------------------------------

    /// A link from the browser extension, as version 6 read it.
    fn from_extension(&mut self, data: &serde_json::Value) {
        let s = |k: &str| data.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let mut nd = NewDownload {
            url: s("url"),
            page_url: s("pageUrl"),
            referer: s("referer"),
            mode: self.settings.default_mode.clone(),
            quality: self.settings.video_quality.clone(),
            audio_format: self.settings.audio_format.clone(),
            ..Default::default()
        };
        if let Some(h) = data.get("headers").and_then(|h| h.as_object()) {
            for (k, v) in h.iter().take(10) {
                if let Some(v) = v.as_str() {
                    nd.headers.push((k.clone(), v.to_string()));
                }
            }
        }
        if let Some(c) = data.get("cookies").and_then(|c| c.as_array()) {
            if let Some(f) = engine::write_cookie_file(c) {
                nd.cookie_file = f.display().to_string();
            }
        }
        let quality = s("quality");
        if settings::QUALITIES.contains(&quality.as_str()) {
            nd.quality = quality;
        }
        let mode = s("mode");
        if mode == "Video" || mode == "Audio" {
            nd.mode = mode;
        }
        let kind = s("kind");
        let title = s("title").split_whitespace().collect::<Vec<_>>().join(" ");
        // Instagram's / Facebook's video and sound tracks (the extension found them playing).
        if kind == "pair" {
            nd.kind = Kind::Pair;
            nd.audio_url = s("audioUrl");
            nd.mode = "Video".into();
            nd.name = title.chars().take(150).collect();
            if nd.name.is_empty() || placeholder_title(&nd.name) {
                nd.name = format!("{} video {}", settings::host_of(if nd.page_url.is_empty() { &nd.url } else { &nd.page_url }).split('.').next().unwrap_or("video"), util::local_stamp("").trim());
                nd.name_guessed = true;
            }
            self.offer(nd);
            return;
        }
        let direct = kind == "file" || (kind != "media" && looks_like_file(&nd.url));
        if direct {
            let given = util::clean_filename(&s("fileName"), "");
            let from_url = util::name_from_url(&nd.url);
            nd.name = if given.is_empty() { from_url.clone() } else { given.clone() };
            if nd.name.is_empty() {
                nd.name = "download".into();
            }
            nd.name_guessed = data.get("nameGuessed").and_then(|v| v.as_bool()).unwrap_or(false) || given.is_empty() || given == from_url;
            nd.size = data.get("fileSize").and_then(|v| v.as_u64()).filter(|s| *s > 0);
            nd.kind = Kind::File;
        } else {
            nd.kind = media_kind(&nd.url);
            nd.name = title.chars().take(150).collect();
            if nd.name.is_empty() || placeholder_title(&nd.name) {
                nd.name = name_from_page(if nd.page_url.is_empty() { &nd.url } else { &nd.page_url });
                nd.name_guessed = true;
            }
            // A stream the page played: the page is the second try.
            // That includes a stream on the page's own site (Eporner's short-lived CDN playlists):
            // yt-dlp reads fresh links from the page.
            if nd.page_url.starts_with("http")
                && nd.page_url != nd.url
                && (engine::ytdlp::is_video_page(&nd.page_url) || engine::ytdlp::same_site(&nd.url, &nd.page_url))
            {
                nd.fallback_url = nd.page_url.clone();
            }
        }
        self.offer(nd);
    }

    /// A link typed or pasted (Add URL, batch, the command line).
    pub fn from_link(&mut self, url: &str, mode: Option<&str>, quality: Option<&str>, batch: &str) {
        let url = url.trim().to_string();
        let kind = if engine::ytdlp::is_video_page(&url) {
            Kind::Video
        } else if url.to_lowercase().contains(".m3u8") {
            Kind::Hls
        } else if looks_like_file(&url) {
            Kind::File
        } else {
            // Unknown: the file engine finds out (a page gives an error that says so, and yt-dlp is tried).
            Kind::File
        };
        let name = if kind == Kind::File { util::name_from_url(&url) } else { name_from_page(&url) };
        let nd = NewDownload {
            name: if name.is_empty() { "download".into() } else { name },
            name_guessed: true,
            kind,
            mode: mode.unwrap_or(&self.settings.default_mode).to_string(),
            quality: quality.unwrap_or(&self.settings.video_quality).to_string(),
            audio_format: self.settings.audio_format.clone(),
            batch: batch.to_string(),
            url,
            ..Default::default()
        };
        self.offer(nd);
    }

    /// Add URL's Download: what Analyze found, straight into the list and started.
    fn from_picked(&mut self, r: crate::ui::addurl::Picked) {
        let analyzed = !r.title.is_empty() || r.file;
        let kind = if analyzed {
            Kind::of_picked(r.file, &r.url)
        } else if engine::ytdlp::is_video_page(&r.url) || !looks_like_file(&r.url) {
            // Not read: a page goes to yt-dlp (a file it isn't), a file link to the engine.
            if r.url.to_lowercase().contains(".m3u8") { Kind::Hls } else { Kind::Video }
        } else {
            Kind::File
        };
        let name = if !r.title.is_empty() {
            r.title.chars().take(150).collect()
        } else if kind == Kind::File {
            util::name_from_url(&r.url)
        } else {
            name_from_page(&r.url)
        };
        let nd = NewDownload {
            name: if name.is_empty() { "download".into() } else { name },
            name_guessed: r.title.is_empty(),
            kind,
            mode: r.mode,
            quality: r.quality,
            audio_format: r.audio_format,
            size: r.size,
            thumbnail: r.thumbnail,
            quick: true,
            url: r.url,
            ..Default::default()
        };
        self.offer(nd);
    }

    /// A new download: asked again when it was downloaded before, then its window (or straight
    /// into the list).
    pub fn offer(&mut self, nd: NewDownload) {
        // The same thing is downloading now, or waits in the list: a question instead of a
        // second copy named "... (2)".
        if !nd.again && self.settings.ask_redownload && self.unfinished(&nd) {
            return;
        }
        // Its file is in its folder already (an anime episode saved before, whose link has
        // changed since): "Already downloaded" instead of a second copy. A name only guessed
        // from the address is checked once its window has the real one.
        if !nd.again && nd.batch.is_empty() && !nd.name_guessed {
            if let Some(path) = self.saved_already(&nd, &self.folder_for(&nd)) {
                self.completes.push(ui::complete::Complete::already(path, nd));
                return;
            }
        }
        if !nd.again && self.settings.ask_redownload {
            if let Some(id) = self.list.find_done(&nd.url, &nd.page_url, &nd.mode) {
                self.asks.push(ui::ask::Ask::redownload(nd, id));
                return;
            }
        }
        if self.settings.capture_dialog && nd.batch.is_empty() && !nd.quick {
            let folder = self.folder_for(&nd);
            let n = self.file_infos.len();
            let quiet = settings::site_listed(&host_of(&nd), &self.settings.quiet_done_sites);
            let ext = if nd.kind == Kind::File { util::ext_of(&nd.name) } else { String::new() };
            let fi = ui::fileinfo::FileInfo::new(nd, folder, n, &self.settings, !quiet, ext);
            self.file_infos.push(fi);
        } else {
            let folder = self.folder_for(&nd);
            self.add(nd, folder, false);
        }
    }

    /// Asks about `nd` when the same thing is unfinished in the list, or its "Download file
    /// info" is still open (then that comes to the front). False: it is new.
    fn unfinished(&mut self, nd: &NewDownload) -> bool {
        let new = nd.same();
        if let Some(id) = self.list.find_unfinished(&new, |id| self.retry.contains_key(&id)) {
            // Clicked again and again: one question is enough.
            if let Some(a) = self.asks.iter().find(|a| a.about() == Some(id)) {
                self.raise = Some(a.key().to_string());
            } else if let Some(i) = self.list.get(id) {
                self.asks.push(ui::ask::Ask::running(nd.clone(), i));
            }
            return true;
        }
        if let Some(fi) = self.file_infos.iter().find(|f| f.nd.same().is(&new) && !f.nd.again) {
            self.raise = Some(fi.key().to_string());
            return true;
        }
        false
    }

    /// Show a download: its row in the list, and its own window (an unfinished one).
    fn show_download(&mut self, id: u64) {
        self.main.selected = vec![id];
        self.progress.entry(id).or_insert_with(|| ui::progress::ProgressWin::new(id, self.settings.show_details));
        self.raise = Some(format!("progress-{id}"));
    }

    /// The file of this download, finished and in `folder` already.
    fn saved_already(&self, nd: &NewDownload, folder: &std::path::Path) -> Option<PathBuf> {
        util::saved_already(folder, &nd.name, nd.kind == Kind::File, nd.kind != Kind::File && nd.mode == "Audio")
    }

    /// Where a download goes: a remembered folder for its type or site, a site rule, the folder
    /// of its file type (when sorting by type), else the download folder.
    pub fn folder_for(&self, nd: &NewDownload) -> PathBuf {
        let f = self.folder_wanted(nd);
        // A folder on a drive that isn't there now (a USB disk, a network drive): Downloads.
        if settings::missing_drive(&f).is_some() { crate::paths::default_download_dir() } else { f }
    }

    fn folder_wanted(&self, nd: &NewDownload) -> PathBuf {
        let host = host_of(nd);
        let ext = if nd.kind == Kind::File { util::ext_of(&nd.name) } else { String::new() };
        for key in [if ext.is_empty() { String::new() } else { format!("ext:{ext}") }, format!("site:{host}")] {
            if key.is_empty() {
                continue;
            }
            if let Some(f) = self.settings.capture_dirs.get(&key) {
                if Path::new(f).is_dir() {
                    return PathBuf::from(f);
                }
            }
        }
        let rules = settings::parse_rules(&self.settings.folder_rules);
        let site = if nd.page_url.is_empty() { &nd.url } else { &nd.page_url };
        if let Some(rule) = settings::match_rule(site, &rules) {
            if !rule.folder.is_empty() {
                return PathBuf::from(&rule.folder);
            }
        }
        let base = self.settings.download_dir();
        let base = if settings::missing_drive(&base).is_some() { crate::paths::default_download_dir() } else { base };
        if self.settings.sort_by_type {
            let cat = if nd.kind == Kind::File {
                util::Category::of(&nd.name)
            } else if nd.mode == "Audio" {
                util::Category::Music
            } else {
                util::Category::Video
            };
            return base.join(cat.name());
        }
        base
    }

    /// Put a download in the list (and start it, or keep it for later).
    pub fn add(&mut self, nd: NewDownload, folder: PathBuf, later: bool) -> Option<u64> {
        let _ = std::fs::create_dir_all(&folder);
        let site_rule_quality = {
            let rules = settings::parse_rules(&self.settings.folder_rules);
            let site = if nd.page_url.is_empty() { nd.url.clone() } else { nd.page_url.clone() };
            settings::match_rule(&site, &rules).map(|r| r.quality.clone()).filter(|q| !q.is_empty())
        };
        let mut name = util::clean_filename(&nd.name, "download");
        if nd.kind != Kind::File {
            let want = if nd.mode == "Audio" { format!(".{}", nd.audio_format) } else { ".mp4".into() };
            if util::ext_of(&name) != want {
                name = format!("{name}{want}");
            }
        }
        let list = &self.list;
        let name = util::available_name(&folder, &name, &|p| list.takes(p));
        let host = host_of(&nd);
        let item = Item {
            url: nd.url,
            page_url: nd.page_url,
            referer: nd.referer,
            headers: nd.headers,
            cookie_file: nd.cookie_file,
            name,
            folder,
            kind: nd.kind,
            mode: nd.mode,
            quality: site_rule_quality.unwrap_or(nd.quality),
            audio_format: nd.audio_format,
            name_guessed: nd.name_guessed,
            size: nd.size,
            status: if later { Status::Paused } else { Status::Queued },
            show_complete: !settings::site_listed(&host, &self.settings.quiet_done_sites),
            fallback_url: nd.fallback_url,
            batch: nd.batch,
            thumbnail: nd.thumbnail,
            audio_url: nd.audio_url,
            ..Default::default()
        };
        let id = self.list.add(item);
        self.changed();
        Some(id)
    }

    // ---- Running downloads ------------------------------------------------------------------

    pub fn start(&mut self, id: u64, ctx: &egui::Context) {
        let Some(item) = self.list.get_mut(id) else { return };
        if self.jobs.contains_key(&id) {
            return;
        }
        item.status = Status::Downloading;
        item.error.clear();
        let req = engine::Request { item: item.clone(), connections: self.settings.connections };
        let c = ctx.clone();
        self.jobs.insert(id, engine::start(req, move || c.request_repaint()));
        if self.settings.show_progress && !self.hidden_progress(id) {
            self.progress.entry(id).or_insert_with(|| ui::progress::ProgressWin::new(id, self.settings.show_details));
        }
        self.changed();
    }

    fn hidden_progress(&self, id: u64) -> bool {
        self.list.get(id).is_some_and(|i| !i.batch.is_empty())
    }

    pub fn resume(&mut self, id: u64) {
        if let Some(i) = self.list.get_mut(id) {
            if matches!(i.status, Status::Paused | Status::Failed) {
                i.status = Status::Queued;
                i.error.clear();
                self.dirty = true;
            }
        }
    }

    pub fn stop(&mut self, id: u64) {
        if let Some(j) = self.jobs.get(&id) {
            j.cancel();
        }
        if let Some(i) = self.list.get_mut(id) {
            if i.status == Status::Queued {
                i.status = Status::Paused;
            }
        }
        self.dirty = true;
    }

    pub fn redownload(&mut self, id: u64) {
        self.stop(id);
        if let Some(i) = self.list.get_mut(id) {
            if i.status == Status::Complete {
                let _ = std::fs::remove_file(i.path());
            }
            let _ = std::fs::remove_file(engine::http::part_path(&i.path()));
            i.downloaded = 0;
            i.parts.clear();
            i.active_ms = 0;
            i.status = Status::Queued;
            i.error.clear();
        }
        self.dirty = true;
    }

    /// Remove downloads from the list (and their files, when asked).
    pub fn delete(&mut self, ids: &[u64], with_files: bool) {
        for &id in ids {
            if let Some(j) = self.jobs.remove(&id) {
                j.cancel();
            }
            self.progress.remove(&id);
            if let Some(i) = self.list.remove(id) {
                let part = engine::http::part_path(&i.path());
                if i.status != Status::Complete {
                    let _ = std::fs::remove_file(&part);
                    let _ = std::fs::remove_dir_all(i.folder.join(format!(".{}.mdhls", i.id)));
                }
                if with_files && i.status == Status::Complete {
                    recycle(&i.path());
                }
            }
        }
        self.main.selected.retain(|s| !ids.contains(s));
        self.dirty = true;
    }

    /// Start what waits, up to the number at once the settings allow.
    fn schedule(&mut self, ctx: &egui::Context) {
        let running = self.jobs.len() as u32;
        let room = self.settings.max_concurrent_downloads.saturating_sub(running);
        if room == 0 {
            return;
        }
        let waiting: Vec<u64> = self.list.items.iter().filter(|i| i.status == Status::Queued).map(|i| i.id).take(room as usize).collect();
        for id in waiting {
            self.start(id, ctx);
        }
    }

    /// Bring the running downloads' figures into the list; finish the ones that ended.
    fn follow(&mut self) {
        let mut ended = Vec::new();
        // Running downloads are kept every few seconds: a crash loses at most that much.
        if !self.jobs.is_empty() {
            self.dirty = true;
        }
        for (id, job) in &self.jobs {
            let live = job.snapshot();
            if let Some(item) = self.list.get_mut(*id) {
                item.downloaded = live.downloaded;
                if live.total.is_some() {
                    item.size = live.total;
                }
                item.active_ms = live.active_ms;
                if let Some(r) = live.resumable {
                    item.resumable = Some(r);
                }
                if item.kind == Kind::File {
                    item.parts = live.parts.iter().map(|p| (p.start, p.end, p.done)).collect();
                }
            }
            if let Some(result) = live.finished {
                ended.push((*id, result, live.real_name));
            }
        }
        for (id, result, real_name) in ended {
            self.jobs.remove(&id);
            self.finish(id, result, real_name);
        }
    }

    fn finish(&mut self, id: u64, result: Result<PathBuf, String>, real_name: Option<String>) {
        let show_complete = self.settings.show_complete && !self.snoozed();
        let Some(item) = self.list.get_mut(id) else { return };
        match result {
            Ok(path) => {
                let mut path = path;
                // The server's own name replaces one made from the link.
                if item.name_guessed && item.kind == Kind::File {
                    if let Some(real) = real_name.filter(|r| !r.is_empty() && *r != item.name) {
                        let free = util::available_name(&item.folder, &real, &|_| false);
                        let to = item.folder.join(&free);
                        if std::fs::rename(&path, &to).is_ok() {
                            path = to;
                        }
                    }
                }
                item.name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| item.name.clone());
                if let Some(dir) = path.parent() {
                    item.folder = dir.to_path_buf();
                }
                item.status = Status::Complete;
                item.finished = util::now();
                self.retry.remove(&id);
                item.parts.clear();
                item.error.clear();
                if let Ok(m) = std::fs::metadata(&path) {
                    item.size = Some(m.len());
                    item.downloaded = m.len();
                }
                if !item.cookie_file.is_empty() {
                    let _ = std::fs::remove_file(&item.cookie_file);
                    item.cookie_file.clear();
                }
                let item = item.clone();
                self.progress.remove(&id);
                if show_complete && item.show_complete && item.batch.is_empty() {
                    self.completes.push(ui::complete::Complete::of(&item));
                }
            }
            Err(e) if e == engine::STOPPED => {
                item.status = Status::Paused;
            }
            Err(e) => {
                item.status = Status::Failed;
                // A download that got further since its last failure is not failing over
                // and over (a long one on a shaky network): its tries count from the first.
                let try_no = match self.retry.get(&id) {
                    Some(r) if item.downloaded <= r.2 => r.1 + 1,
                    _ => 1,
                };
                match retry_wait(&e, try_no) {
                    // A reason that may pass (a busy site, the network): it starts again by
                    // itself after a wait, keeping what it downloaded.
                    Some(wait) => {
                        crate::util::log(&format!("download {id} failed ({e}); trying again in {} s ({try_no} of {RETRY_FAILED})", wait.as_secs()));
                        item.error = format!("{e} (trying again by itself in {} s, {try_no} of {RETRY_FAILED})", wait.as_secs());
                        self.retry.insert(id, (Instant::now() + wait, try_no, item.downloaded));
                    }
                    None => {
                        item.error = e;
                        self.retry.remove(&id);
                    }
                }
                if let Some(p) = self.progress.get_mut(&id) {
                    p.failed = true;
                }
            }
        }
        self.dirty = true;
    }

    /// Failed downloads whose wait is over go back in the queue (they start as there is room).
    fn retry_due(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let due: Vec<u64> = self.retry.iter().filter(|(_, r)| r.0 <= now).map(|(id, _)| *id).collect();
        for id in due {
            match self.list.get_mut(id) {
                Some(i) if i.status == Status::Failed => {
                    i.status = Status::Queued;
                    i.error.clear();
                    self.dirty = true;
                }
                // Removed, or started by hand meanwhile (then its tries go on counting).
                Some(i) if i.status != Status::Complete => continue,
                _ => {
                    self.retry.remove(&id);
                    continue;
                }
            }
            // Kept (with its time passed) so the next failure counts as the next try.
            if let Some(r) = self.retry.get_mut(&id) {
                r.0 = now + Duration::from_secs(365 * 24 * 3600);
            }
        }
        if let Some(next) = self.retry.values().map(|r| r.0).min() {
            ctx.request_repaint_after(next.saturating_duration_since(now).min(Duration::from_secs(5)));
        }
    }

    pub fn snoozed(&self) -> bool {
        self.snoozed_until_restart || self.settings.complete_snoozed_until > util::now()
    }

    fn save_now(&mut self) {
        self.list.save();
        self.settings.save();
        self.dirty = false;
        self.last_save = Instant::now();
    }

    // ---- Each frame -------------------------------------------------------------------------

    fn take_events(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.events.try_recv() {
            match e {
                Event::Download(data) => self.from_extension(&data),
                Event::Quit => self.quit(ctx),
                Event::Show(links) => {
                    self.show_window(ctx);
                    for l in links {
                        self.from_link(&l, None, None, "");
                    }
                }
            }
        }
        #[cfg(windows)]
        while let Ok(t) = self.tray.try_recv() {
            use crate::win::TrayEvent;
            match t {
                TrayEvent::Show => self.show_window(ctx),
                TrayEvent::AddUrl => self.open_add_url(),
                TrayEvent::ScreenRecorder => {
                    self.open_screen_recorder(ctx);
                }
                TrayEvent::AudioRecorder => {
                    self.open_audio_recorder(ctx);
                }
                TrayEvent::Exit => self.ask_quit(ctx, true),
            }
        }
    }

    /// The recorders: opened, or brought to the front when they are open already.
    pub fn open_screen_recorder(&mut self, ctx: &egui::Context) {
        if self.screen_recorder.is_none() {
            self.screen_recorder = Some(crate::rec::screenwin::ScreenRecorder::new(ctx));
        }
        self.raise = Some(crate::rec::screenwin::ID.into());
        ctx.request_repaint();
    }

    pub fn open_audio_recorder(&mut self, ctx: &egui::Context) {
        if self.audio_recorder.is_none() {
            self.audio_recorder = Some(crate::rec::audiowin::AudioRecorder::new(ctx));
        }
        self.raise = Some(crate::rec::audiowin::ID.into());
        ctx.request_repaint();
    }

    pub fn recording(&self) -> bool {
        self.screen_recorder.as_ref().is_some_and(|r| r.busy()) || self.audio_recorder.as_ref().is_some_and(|r| r.busy())
    }

    /// What is being recorded is saved before the app goes.
    fn finish_recordings(&mut self) {
        if let Some(r) = &mut self.screen_recorder {
            r.finish();
        }
        if let Some(r) = &mut self.audio_recorder {
            r.finish();
        }
    }

    pub fn open_add_url(&mut self) {
        if self.add_url.is_none() {
            let clip = clipboard_link();
            self.add_url = Some(ui::addurl::AddUrl::new(clip, &self.settings));
        }
    }

    pub fn show_window(&mut self, ctx: &egui::Context) {
        self.hidden = false;
        #[cfg(windows)]
        crate::win::show_main();
        #[cfg(not(windows))]
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// To the tray. On Windows the window is minimized and taken off the taskbar, not hidden:
    /// a hidden window is never painted, and the app (the tray's Open, the progress windows,
    /// the queue) runs from the main window's paints.
    pub fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.hidden = true;
        self.hidden_at = Instant::now();
        #[cfg(windows)]
        {
            let _ = ctx;
            crate::win::hide_main();
        }
        #[cfg(not(windows))]
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    pub fn ask_quit(&mut self, ctx: &egui::Context, from_tray: bool) {
        let running = self.jobs.len();
        if running > 0 || self.settings.confirm_before_exit {
            if !self.asks.iter().any(|a| a.is_quit()) {
                self.asks.push(ui::ask::Ask::quit(running));
            }
            if from_tray {
                self.show_window(ctx);
            }
        } else {
            self.quit(ctx);
        }
    }

    pub fn quit(&mut self, ctx: &egui::Context) {
        self.finish_recordings();
        for j in self.jobs.values() {
            j.cancel();
        }
        // The downloads stop and keep their parts for next time.
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.jobs.values().any(|j| !j.done()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.follow();
        self.save_now();
        self.quitting = true;
        #[cfg(windows)]
        crate::win::remove_tray();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn windows(&mut self, ctx: &egui::Context) {
        // Add URL.
        if let Some(w) = &mut self.add_url {
            let out = w.show(ctx);
            match out {
                crate::dialogs::Outcome::Open => {}
                crate::dialogs::Outcome::Closed => self.add_url = None,
                crate::dialogs::Outcome::Done(r) => {
                    self.add_url = None;
                    if !r.file {
                        self.settings.default_mode = r.mode.clone();
                        self.settings.audio_format = r.audio_format.clone();
                    }
                    self.from_picked(r);
                }
            }
        }
        // Download file info.
        let mut i = 0;
        while i < self.file_infos.len() {
            let out = self.file_infos[i].show(ctx, &self.list);
            match out {
                crate::dialogs::Outcome::Open => i += 1,
                crate::dialogs::Outcome::Closed => {
                    self.file_infos.remove(i);
                }
                crate::dialogs::Outcome::Done(choice) => {
                    let fi = self.file_infos.remove(i);
                    self.take_file_info(fi, choice, ctx);
                }
            }
        }
        // Progress windows.
        let ids: Vec<u64> = self.progress.keys().copied().collect();
        for id in ids {
            let Some(item) = self.list.get(id).cloned() else {
                self.progress.remove(&id);
                continue;
            };
            let live = self.jobs.get(&id).map(|j| j.snapshot());
            let glide = self.glides.entry(id).or_default();
            let Some(w) = self.progress.get_mut(&id) else { continue };
            match w.show(ctx, &item, live.as_ref(), glide) {
                ui::progress::Action::None => {}
                ui::progress::Action::Close => {
                    self.settings.show_details = w.details;
                    self.progress.remove(&id);
                }
                ui::progress::Action::Hide => {
                    self.settings.show_details = w.details;
                    self.progress.remove(&id);
                }
                ui::progress::Action::Pause => self.stop(id),
                ui::progress::Action::Resume => self.resume(id),
                ui::progress::Action::Cancel => {
                    self.stop(id);
                    self.progress.remove(&id);
                }
                ui::progress::Action::Retry => self.resume(id),
            }
        }
        // Download complete.
        let mut i = 0;
        while i < self.completes.len() {
            match self.completes[i].show(ctx, i) {
                crate::dialogs::Outcome::Open => i += 1,
                out => {
                    let mut c = self.completes.remove(i);
                    if let Some(nd) = c.already.take() {
                        // "Already downloaded": nothing of the list's; Download again offers it anew.
                        if c.again {
                            let mut nd = *nd;
                            nd.again = true;
                            self.offer(nd);
                        }
                        let _ = out;
                        continue;
                    }
                    if c.dont_show {
                        self.settings.show_complete = false;
                    }
                    if let Some(s) = c.snooze {
                        match s.seconds() {
                            Some(sec) => self.settings.complete_snoozed_until = util::now() + sec,
                            None => self.snoozed_until_restart = true,
                        }
                    }
                    if let Some(moved) = c.moved_to.clone() {
                        if let Some(it) = self.list.get_mut(c.id) {
                            if let Some(dir) = moved.parent() {
                                it.folder = dir.to_path_buf();
                            }
                        }
                    }
                    let _ = out;
                    self.dirty = true;
                }
            }
        }
        // Options.
        if let Some(o) = &mut self.options {
            match o.show(ctx) {
                crate::dialogs::Outcome::Open => {}
                crate::dialogs::Outcome::Closed => {
                    // The theme tried in Options goes back to the one saved.
                    ui::theme::set(ctx, &self.settings.theme);
                    self.options = None;
                }
                crate::dialogs::Outcome::Done(new) => {
                    let start_changed = new.start_with_windows != self.settings.start_with_windows;
                    let capture_changed = new.extension_capture != self.settings.extension_capture;
                    self.settings = *new;
                    #[cfg(windows)]
                    if start_changed {
                        crate::win::set_start_with_windows(self.settings.start_with_windows);
                    }
                    if capture_changed {
                        if let Some(s) = &self.server {
                            s.capture.store(self.settings.extension_capture, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    self.update.auto = self.settings.auto_check_updates;
                    ui::theme::set(ctx, &self.settings.theme);
                    self.options = None;
                    self.dirty = true;
                }
            }
        }
        // Batch download.
        if let Some(b) = &mut self.batch {
            match b.show(ctx) {
                crate::dialogs::Outcome::Open => {}
                crate::dialogs::Outcome::Closed => self.batch = None,
                crate::dialogs::Outcome::Done(r) => {
                    self.batch = None;
                    let tag = format!("Batch {}", util::local_stamp("").trim());
                    for link in r.links {
                        self.from_link(&link, Some(&r.mode), Some(&r.quality), &tag);
                    }
                    if r.later {
                        for it in self.list.items.iter_mut().filter(|i| i.batch == tag && i.status == Status::Queued) {
                            it.status = Status::Paused;
                        }
                    }
                }
            }
        }
        // Questions.
        let mut i = 0;
        while i < self.asks.len() {
            if let Some(item) = self.asks[i].about().and_then(|id| self.list.get(id)) {
                self.asks[i].follow(item);
            }
            match self.asks[i].show(ctx, i) {
                crate::dialogs::Outcome::Open => i += 1,
                crate::dialogs::Outcome::Closed => {
                    self.asks.remove(i);
                }
                crate::dialogs::Outcome::Done(answer) => {
                    let a = self.asks.remove(i);
                    self.answer(a, answer, ctx);
                }
            }
        }
        if let Some(key) = self.raise.take() {
            crate::dialogs::raise(ctx, &key);
        }
        // Properties.
        if let Some(p) = &mut self.properties {
            match p.show(ctx, &self.list) {
                crate::dialogs::Outcome::Open => {}
                crate::dialogs::Outcome::Closed => self.properties = None,
                crate::dialogs::Outcome::Done((id, name)) => {
                    self.properties = None;
                    self.rename(id, &name);
                }
            }
        }
        // Recorders and the editor.
        let mut leave = false;
        if let Some(r) = &mut self.screen_recorder {
            let open = r.show(ctx).is_open();
            leave = r.exit;
            if let Some(f) = r.edit.take() {
                self.editor.get_or_insert_with(|| crate::rec::editorwin::MediaEditor::new(None)).open_file(f);
                self.raise = Some("media-editor".into());
            }
            if !open {
                self.screen_recorder = None;
            }
        }
        if leave {
            self.quit(ctx);
        }
        if let Some(r) = &mut self.audio_recorder {
            if !r.show(ctx).is_open() {
                self.audio_recorder = None;
            }
        }
        if let Some(r) = &mut self.editor {
            if !r.show(ctx).is_open() {
                self.editor = None;
            }
        }
        if let Some(b) = &mut self.browser_help {
            if !b.show(ctx, self.server.as_ref()).is_open() {
                self.browser_help = None;
            }
        }
        if self.about && !ui::about::show(ctx, &mut self.update).is_open() {
            self.about = false;
        }
    }

    fn take_file_info(&mut self, fi: ui::fileinfo::FileInfo, choice: ui::fileinfo::Choice, ctx: &egui::Context) {
        let host = host_of(&fi.nd);
        let ext = fi.ext.clone();
        let folder = PathBuf::from(choice.folder.trim());
        let mut nd = fi.nd;
        let typed = choice.name.trim().to_string();
        if !typed.is_empty() && typed != nd.name {
            nd.name = typed;
            nd.name_guessed = false;
        } else if !fi.guessed_name.is_empty() && typed == fi.guessed_name {
            nd.name_guessed = true;
        }
        if nd.kind == Kind::File && util::ext_of(&nd.name).is_empty() && !ext.is_empty() {
            nd.name.push_str(&ext);
        }
        nd.mode = choice.mode;
        nd.quality = choice.quality;
        nd.audio_format = choice.audio_format;
        // What the window's boxes remember.
        let s = &mut self.settings;
        s.capture_last_dir = folder.display().to_string();
        for (key, want) in [(if ext.is_empty() { String::new() } else { format!("ext:{ext}") }, choice.remember_ext), (format!("site:{host}"), choice.remember_site)] {
            if key.is_empty() || key == "site:" {
                continue;
            }
            if want {
                s.capture_dirs.insert(key, folder.display().to_string());
            } else {
                s.capture_dirs.remove(&key);
            }
        }
        if !host.is_empty() {
            s.quiet_done_sites = settings::set_site(&s.quiet_done_sites, &host, !choice.show_complete);
        }
        if !nd.again {
            if let Some(path) = self.saved_already(&nd, &folder) {
                self.completes.push(ui::complete::Complete::already(path, nd));
                self.dirty = true;
                return;
            }
        }
        if let Some(id) = self.add(nd, folder, choice.later) {
            if let Some(it) = self.list.get_mut(id) {
                it.show_complete = choice.show_complete;
            }
            if !choice.later && self.jobs.len() < self.settings.max_concurrent_downloads as usize {
                self.start(id, ctx);
            }
        }
        self.dirty = true;
    }

    fn answer(&mut self, ask: ui::ask::Ask, answer: usize, ctx: &egui::Context) {
        use ui::ask::Kind as K;
        match ask.kind {
            K::Redownload { nd, existing } => match answer {
                0 => {
                    let mut nd = *nd;
                    nd.again = true;
                    self.offer(nd);
                }
                1 => {
                    if let Some(i) = self.list.get(existing) {
                        #[cfg(windows)]
                        crate::win::open(&i.path());
                    }
                }
                _ => {}
            },
            K::Running { nd, existing } => match answer {
                0 => match self.list.get(existing).map(|i| (i.status, i.path())) {
                    Some((Status::Complete, _path)) => {
                        #[cfg(windows)]
                        crate::win::open(&_path);
                    }
                    Some((status, _)) => {
                        if status == Status::Paused {
                            self.resume(existing);
                        }
                        self.show_download(existing);
                    }
                    // Removed from the list meanwhile: nothing left to show, so it downloads.
                    None => self.offer(*nd),
                },
                1 => {
                    let mut nd = *nd;
                    nd.again = true;
                    self.offer(nd);
                }
                _ => {}
            },
            K::Delete { ids } => match answer {
                0 => self.delete(&ids, false),
                1 => self.delete(&ids, true),
                _ => {}
            },
            K::Quit => {
                if answer == 0 {
                    self.quit(ctx);
                }
            }
            K::Info => {}
        }
    }

    pub fn rename(&mut self, id: u64, name: &str) {
        let name = util::clean_filename(name, "");
        let Some(item) = self.list.get_mut(id) else { return };
        if name.is_empty() || name == item.name {
            return;
        }
        if item.status == Status::Complete {
            let to = item.folder.join(&name);
            if to.exists() || std::fs::rename(item.path(), &to).is_err() {
                return;
            }
        } else if self.jobs.contains_key(&id) {
            // Renamed once it is finished... simplest: it takes the name for its next start.
        }
        item.name = name;
        item.name_guessed = false;
        item.custom_name = true;
        self.dirty = true;
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if !self.started {
            self.started = true;
            for l in std::mem::take(&mut self.pending_links) {
                self.from_link(&l, None, None, "");
            }
        }
        // A start with Windows: to the tray once the window is up (eframe shows it after its
        // first frame).
        if self.start_hidden && self.frames == 3 {
            self.start_hidden = false;
            self.hide_to_tray(ctx);
        }
        // Brought back some other way (Alt+Tab): it is no longer in the tray.
        if self.hidden && self.hidden_at.elapsed() > Duration::from_secs(1) && ctx.input(|i| i.viewport().minimized) == Some(false) {
            self.show_window(ctx);
        }
        ui::theme::follow_windows(ctx);
        ui::theme::tick(ctx);
        self.update.tick();
        ui::theme::title_bar(ctx);
        self.take_events(ctx);
        self.follow();
        self.retry_due(ctx);
        self.schedule(ctx);

        // The window's close button: to the tray, or quit.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.settings.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
            } else if self.jobs.is_empty() && !self.settings.confirm_before_exit {
                self.quit(ctx);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.ask_quit(ctx, false);
            }
        }

        ui::mainwin::show(self, ctx);
        self.windows(ctx);

        #[cfg(windows)]
        crate::win::keep_awake(!self.jobs.is_empty() || self.recording());

        if self.dirty && self.last_save.elapsed() > Duration::from_secs(3) {
            self.save_now();
        }
        // Running downloads refresh the window; a hidden window keeps the windows of its
        // downloads alive with a few frames a second.
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(if self.hidden { 250 } else { 100 }));
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.finish_recordings();
        for j in self.jobs.values() {
            j.cancel();
        }
        self.save_now();
        #[cfg(windows)]
        crate::win::remove_tray();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // The theme's: it shows in the hairlines between panels.
        ui::theme::pal().bg.to_normalized_gamma_f32()
    }
}

// ---- Helpers --------------------------------------------------------------------------------

pub fn main_title() -> String {
    format!("Media Downloader {}", crate::VERSION)
}

fn host_of(nd: &NewDownload) -> String {
    settings::host_of(if nd.page_url.is_empty() { &nd.url } else { &nd.page_url })
}

/// A link that names a file (by its extension), not a page.
pub fn looks_like_file(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    let ext = util::ext_of(u.path());
    const FILES: &[&str] = &[
        ".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz", ".iso", ".exe", ".msi", ".apk", ".dmg", ".deb", ".rpm",
        ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".epub", ".txt", ".csv", ".mp3", ".m4a", ".flac",
        ".wav", ".ogg", ".opus", ".aac", ".mp4", ".mkv", ".webm", ".avi", ".mov", ".m4v", ".flv", ".wmv", ".3gp", ".jpg",
        ".jpeg", ".png", ".gif", ".webp", ".bin", ".img", ".torrent", ".jar", ".cab", ".msix", ".appx",
    ];
    FILES.contains(&ext.as_str())
}

/// A stream the extension caught: HLS, a plain media file, or a page for yt-dlp.
fn media_kind(url: &str) -> Kind {
    let lower = url.to_lowercase();
    if lower.contains(".m3u8") {
        Kind::Hls
    } else if lower.contains(".mpd") || engine::ytdlp::is_video_page(url) {
        Kind::Video
    } else if looks_like_file(url) || lower.contains("videoplayback") || lower.contains(".mp4") || lower.contains("bytestart") {
        // A plain media file: the app's own engine (Instagram's chat videos are these).
        Kind::File
    } else {
        Kind::Video
    }
}

fn placeholder_title(t: &str) -> bool {
    let l = t.to_lowercase();
    l.is_empty() || l == "video" || l == "instagram" || l == "facebook" || l.starts_with("http") || l.len() < 2
}

fn name_from_page(url: &str) -> String {
    let Ok(u) = url::Url::parse(url) else { return "video".into() };
    let last = u.path_segments().and_then(|s| s.filter(|x| !x.is_empty()).next_back()).unwrap_or("");
    let name = util::clean_filename(&util::percent_decode(last), "");
    if name.is_empty() || name.len() < 3 {
        let host = u.host_str().unwrap_or("video").trim_start_matches("www.");
        format!("{host} video")
    } else {
        name
    }
}

fn clipboard_link() -> String {
    #[cfg(windows)]
    {
        let t = crate::win::clipboard_text().unwrap_or_default();
        let t = t.trim();
        if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
            return t.to_string();
        }
    }
    String::new()
}

/// Send a file to the Recycle Bin (it can be got back).
pub fn recycle(path: &Path) {
    #[cfg(windows)]
    {
        let script = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{}','OnlyErrorDialogs','SendToRecycleBin')",
            path.display().to_string().replace('\'', "''")
        );
        let _ = engine::tools::command(Path::new("powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn();
    }
}

/// How many times a download that failed for a reason that may pass starts again by itself.
const RETRY_FAILED: u32 = 5;

/// The wait before failed download `e` starts again by itself (try `try_no`, from 1), or None
/// when it doesn't: its reason won't pass by waiting (a missing file, a refused sign-in, a full
/// disk), or its tries are over. A busy site ("too many requests") gets longer waits.
fn retry_wait(e: &str, try_no: u32) -> Option<Duration> {
    if try_no > RETRY_FAILED {
        return None;
    }
    let l = e.to_ascii_lowercase();
    let busy = ["429", "503", "too many requests", "slow down", "kept refusing"].iter().any(|k| l.contains(k));
    let passing = busy
        || [
            "timed out", "connection aborted", "remotedisconnected", "eof occurred", "failed to parse json", "connection failed", "connection broke", "closed the connection", "broke off",
            "server had a problem", "(http 5", "http error 5", "status code 5", "stalled", "kept failing", "connection reset", "os error 10054",
            "os error 10060", "dns", "address could not be found", "could not be read", "piece could not be downloaded",
        ]
        .iter()
        .any(|k| l.contains(k));
    let never = ["404", "403", "401", "410", "disk", "can't write", "sign in", "expired"].iter().any(|k| l.contains(k));
    if !passing || never && !busy {
        return None;
    }
    let secs = if busy { (60 * try_no as u64).min(300) } else { (15u64 << (try_no - 1)).min(120) };
    Some(Duration::from_secs(secs))
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn a_busy_site_is_tried_again_and_a_missing_file_is_not() {
        let busy = "A piece could not be downloaded: https://x/seg.png: status code 429";
        assert_eq!(retry_wait(busy, 1), Some(Duration::from_secs(60)));
        assert_eq!(retry_wait(busy, 3), Some(Duration::from_secs(180)));
        assert_eq!(retry_wait(busy, RETRY_FAILED + 1), None);
        assert_eq!(retry_wait("The connection timed out", 2), Some(Duration::from_secs(30)));
        assert_eq!(retry_wait("Failed to parse JSON (caused by JSONDecodeError(...))", 1), Some(Duration::from_secs(15)));
        assert_eq!(retry_wait("Unable to download JSON metadata: HTTP Error 502: Bad Gateway", 1), Some(Duration::from_secs(15)));
        assert_eq!(retry_wait(&format!("{} (x)", engine::REFUSED), 1), Some(Duration::from_secs(60)));
        assert_eq!(retry_wait("The file is no longer on the server (404)", 1), None);
        assert_eq!(retry_wait("A piece could not be downloaded: https://x/a.ts: status code 404", 1), None);
        assert_eq!(retry_wait("Not enough room on the disk: x", 1), None);
        assert_eq!(retry_wait("yt-dlp finished without a file", 1), None);
    }
}
