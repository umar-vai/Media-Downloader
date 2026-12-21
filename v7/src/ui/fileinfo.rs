//! "Download file info": before a download starts, its name and folder can be changed, as in
//! version 6 (and IDM): the folder remembered for this file type or this site, and whether this
//! site's downloads show "Download complete". A video shows its title and qualities once read.

use std::sync::{Arc, Mutex};

use crate::app::NewDownload;
use crate::dialogs::{self, Outcome};
use crate::model::{Kind, List};
use crate::settings::{self, Settings};
use crate::util;
use crate::winui::{self, ButtonKind, r};

pub struct Choice {
    pub name: String,
    pub folder: String,
    pub later: bool,
    pub remember_ext: bool,
    pub remember_site: bool,
    pub show_complete: bool,
    pub mode: String,
    pub quality: String,
    pub audio_format: String,
}

#[derive(Default)]
struct Found {
    name: Option<String>,
    size: Option<u64>,
    heights: Vec<u32>,
    error: Option<String>,
    thumbnail: String,
    done: bool,
}

pub struct FileInfo {
    pub nd: NewDownload,
    pub ext: String,
    pub guessed_name: String,
    name: String,
    folder: String,
    host: String,
    remember_ext: bool,
    remember_site: bool,
    show_complete: bool,
    mode: String,
    quality: String,
    audio_format: String,
    found: Arc<Mutex<Found>>,
    nth: usize,
    key: String,
    status: String,
    folder_note: String,
}

const W: f32 = 540.0;

impl FileInfo {
    /// Its window (see `dialogs::raise`).
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn new(nd: NewDownload, folder: std::path::PathBuf, nth: usize, s: &Settings, show_complete: bool, ext: String) -> Self {
        let host = settings::host_of(if nd.page_url.is_empty() { &nd.url } else { &nd.page_url });
        let saved = |k: &str| s.capture_dirs.get(k).is_some_and(|f| std::path::Path::new(f) == folder);
        let remember_ext = !ext.is_empty() && saved(&format!("ext:{ext}"));
        let remember_site = saved(&format!("site:{host}"));
        let (folder, folder_note) = match settings::missing_drive(&folder) {
            Some(d) => (crate::paths::default_download_dir(), format!("{d} isn't here: saving in Downloads")),
            None => (folder, String::new()),
        };
        let found = Arc::new(Mutex::new(Found::default()));
        // Look up the real name, size or qualities while the window is open.
        {
            let found = found.clone();
            let mut item = crate::model::Item::default();
            item.url = nd.url.clone();
            item.page_url = nd.page_url.clone();
            item.referer = nd.referer.clone();
            item.headers = nd.headers.clone();
            item.cookie_file = nd.cookie_file.clone();
            let kind = nd.kind.clone();
            std::thread::spawn(move || {
                let mut f = Found::default();
                match kind {
                    Kind::File => match crate::engine::http::probe(&item.url, &item) {
                        Ok(p) => {
                            f.name = p.name;
                            f.size = p.total;
                        }
                        Err(e) => f.error = Some(e),
                    },
                    Kind::Video => match crate::engine::ytdlp::analyze(&item, &item.url) {
                        Ok(info) => {
                            if !info.title.is_empty() {
                                f.name = Some(info.title);
                            }
                            f.size = info.size;
                            f.heights = info.heights;
                            f.thumbnail = info.thumbnail;
                        }
                        Err(e) => f.error = Some(e),
                    },
                    Kind::Hls | Kind::Pair => {}
                }
                f.done = true;
                if let Ok(mut slot) = found.lock() {
                    *slot = f;
                }
            });
        }
        let key = format!("file-info-{}", crate::util::random_hex(4));
        FileInfo {
            guessed_name: if nd.name_guessed { nd.name.clone() } else { String::new() },
            name: nd.name.clone(),
            folder: folder.display().to_string(),
            remember_ext,
            remember_site,
            show_complete,
            mode: nd.mode.clone(),
            quality: nd.quality.clone(),
            audio_format: nd.audio_format.clone(),
            host,
            ext,
            found,
            nth,
            key,
            status: String::new(),
            folder_note,
            nd,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, list: &List) -> Outcome<Choice> {
        // What the lookup found: the real name replaces the guessed one (unless it was typed over).
        let (size, heights, done, error) = {
            let mut f = self.found.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(n) = f.name.take() {
                let n = util::clean_filename(&n, "");
                if !n.is_empty() && (self.name == self.guessed_name || self.guessed_name.is_empty() && self.nd.kind == Kind::Video && self.nd.name_guessed) {
                    self.name = n.chars().take(180).collect();
                    self.guessed_name = self.name.clone();
                }
            }
            if !f.thumbnail.is_empty() && self.nd.thumbnail.is_empty() {
                self.nd.thumbnail = f.thumbnail.clone();
            }
            (f.size.or(self.nd.size), f.heights.clone(), f.done, f.error.clone())
        };
        if !done {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let video = matches!(self.nd.kind, Kind::Video | Kind::Hls);
        let h = if video { 330.0 } else { 290.0 };
        let title = "Download file info";
        let key = self.key.clone();
        dialogs::window_ex(ctx, &key, title, [W, h], true, winui::BG(), self.nth, true, |ui, o| {
            let p = ui.painter().clone();
            let mut y = 14.0;
            winui::text(&p, o.x + 14.0, o.y + y + 4.0, "URL", winui::MUTED());
            winui::readonly_field(ui, r(o, 90.0, y - 8.0, W - 104.0, 22.0), &self.nd.url, ("fi-url", &key));
            y += 30.0;
            winui::text(&p, o.x + 14.0, o.y + y + 4.0, "Save as", winui::MUTED());
            winui::text_field(ui, r(o, 90.0, y - 8.0, W - 104.0, 24.0), &mut self.name, ("fi-name", &key), true);
            y += 32.0;
            winui::text(&p, o.x + 14.0, o.y + y + 4.0, "Save to", winui::MUTED());
            winui::text_field(ui, r(o, 90.0, y - 8.0, W - 190.0, 24.0), &mut self.folder, ("fi-folder", &key), true);
            if winui::button(ui, r(o, W - 94.0, y - 8.0, 80.0, 24.0), "Browse...", ButtonKind::Normal, false, None).clicked() {
                let from = self.folder.clone();
                winui::start_pick(ui.ctx(), &key, move || winui::file_dialog("Save to").set_directory(&from).pick_folder());
            }
            if let Some(dir) = winui::picked(ui.ctx(), &key) {
                self.folder = dir.display().to_string();
            }
            y += 30.0;
            if video {
                winui::text(&p, o.x + 14.0, o.y + y + 4.0, "Download", winui::MUTED());
                if winui::radio(ui, o + egui::vec2(90.0, y - 3.5), self.mode == "Video", "Video", true) {
                    self.mode = "Video".into();
                }
                if winui::radio(ui, o + egui::vec2(160.0, y - 3.5), self.mode == "Audio", "Audio only", true) {
                    self.mode = "Audio".into();
                }
                if self.mode == "Video" {
                    let mut items: Vec<String> = vec!["Best available".into()];
                    let known: Vec<String> = if heights.is_empty() {
                        settings::QUALITIES[1..].iter().map(|s| s.to_string()).collect()
                    } else {
                        heights.iter().map(|h| format!("{h}p")).collect()
                    };
                    items.extend(known);
                    if !items.contains(&self.quality) {
                        items.push(self.quality.clone());
                    }
                    let at = items.iter().position(|q| *q == self.quality).unwrap_or(0);
                    let list: Vec<&str> = items.iter().map(String::as_str).collect();
                    winui::text(&p, o.x + 270.0, o.y + y + 4.0, "Quality", winui::MUTED());
                    if let Some(i) = winui::combo_light(ui, r(o, 320.0, y - 8.0, 130.0, 24.0), &list, at, true, &format!("{key}-q")) {
                        self.quality = items[i].clone();
                    }
                } else {
                    let formats = ["mp3", "m4a", "opus", "flac", "wav"];
                    let at = formats.iter().position(|f| *f == self.audio_format).unwrap_or(0);
                    winui::text(&p, o.x + 270.0, o.y + y + 4.0, "Format", winui::MUTED());
                    if let Some(i) = winui::combo_light(ui, r(o, 320.0, y - 8.0, 130.0, 24.0), &formats, at, true, &format!("{key}-a")) {
                        self.audio_format = formats[i].to_string();
                    }
                }
                y += 32.0;
            }
            // What is known of it.
            let info = match (size, done, &error) {
                (Some(s), _, _) => format!("Size: {}   ·   {}", util::size(s), self.host),
                (None, false, _) => format!("Reading {}...   ·   {}", if video { "the video" } else { "the file's name and size" }, self.host),
                (None, true, Some(e)) if video => format!("Couldn't read the video ahead ({}); it is tried again when it starts", e.chars().take(80).collect::<String>()),
                _ => format!("Size unknown   ·   {}", self.host),
            };
            winui::fit(ui, &p, o.x + 90.0, o.y + y, &info, winui::MUTED(), o.x + W - 14.0, ("fi-info", &key));
            y += 18.0;
            if !self.folder_note.is_empty() {
                winui::fit(ui, &p, o.x + 90.0, o.y + y, &self.folder_note, winui::ERROR(), o.x + W - 14.0, ("fi-note", &key));
                y += 16.0;
            }
            y += 4.0;
            if !self.ext.is_empty() {
                winui::checkbox(ui, o + egui::vec2(90.0, y), &mut self.remember_ext, &format!("Always save {} files in this folder", self.ext), true);
                y += 22.0;
            }
            if !self.host.is_empty() {
                winui::checkbox(ui, o + egui::vec2(90.0, y), &mut self.remember_site, &format!("Always save downloads from {} in this folder", self.host), true);
                y += 22.0;
                winui::checkbox(ui, o + egui::vec2(90.0, y), &mut self.show_complete, &format!("Show \"Download complete\" for {}", self.host), true);
            }
            let _ = y;
            if !self.status.is_empty() {
                winui::fit(ui, &p, o.x + 14.0, o.y + h - 46.0, &self.status, winui::ERROR(), o.x + W - 14.0, ("fi-status", &key));
            }
            let by = h - 36.0;
            let start = winui::button(ui, r(o, W - 352.0, by, 130.0, 28.0), "Start download", ButtonKind::Accent, false, None);
            let later = winui::button(ui, r(o, W - 214.0, by, 110.0, 28.0), "Download later", ButtonKind::Normal, false, None);
            let cancel = winui::button(ui, r(o, W - 96.0, by, 82.0, 28.0), "Cancel", ButtonKind::Normal, false, None);
            if cancel.clicked() || winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if start.clicked() || later.clicked() || winui::enter_pressed(ui) {
                let name = self.name.split_whitespace().collect::<Vec<_>>().join(" ");
                let folder = self.folder.trim().to_string();
                if name.is_empty() {
                    self.status = "Type a file name.".into();
                    return Outcome::Open;
                }
                if folder.is_empty() {
                    self.status = "Choose where to save the file.".into();
                    return Outcome::Open;
                }
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    self.status = match settings::missing_drive(std::path::Path::new(&folder)) {
                        Some(d) => format!("{d} not found. Choose another folder."),
                        None => format!("Can't use that folder: {e}"),
                    };
                    return Outcome::Open;
                }
                let _ = list;
                return Outcome::Done(Choice {
                    name,
                    folder,
                    later: later.clicked(),
                    remember_ext: self.remember_ext,
                    remember_site: self.remember_site,
                    show_complete: self.show_complete,
                    mode: self.mode.clone(),
                    quality: self.quality.clone(),
                    audio_format: self.audio_format.clone(),
                });
            }
            Outcome::Open
        })
    }
}
