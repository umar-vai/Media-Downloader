//! Add URL, with version 6's Analyze: a link pasted (or the clipboard's) is read at once, its
//! picture, title, channel, length, size and real qualities shown, and one click on Download
//! puts it in the list and starts it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Rect, Stroke, StrokeKind, vec2};

use crate::dialogs::{self, Outcome};
use crate::model::{Item, Kind};
use crate::settings::{QUALITIES, Settings};
use crate::util;
use crate::winui::{self, ButtonKind, r};

pub struct Picked {
    pub url: String,
    pub mode: String,
    pub quality: String,
    pub audio_format: String,
    /// What Analyze found: the name and picture the download takes.
    pub title: String,
    pub thumbnail: String,
    pub size: Option<u64>,
    /// A plain file (not a video page).
    pub file: bool,
}

#[derive(Clone, Default)]
struct Found {
    title: String,
    uploader: String,
    platform: String,
    duration: f64,
    size: Option<u64>,
    heights: Vec<u32>,
    thumbnail: String,
    file: bool,
}

enum Look {
    Idle,
    Reading(u64),
    Done(Found),
    Failed(String),
}

pub struct AddUrl {
    url: String,
    mode: String,
    quality: String,
    audio_format: String,
    status: String,
    focused: bool,
    look: Arc<Mutex<Look>>,
    generation: u64,
    looked_at: String,
    changed_at: Option<Instant>,
}

const W: f32 = 600.0;
const H: f32 = 330.0;
const FORMATS: [&str; 5] = ["mp3", "m4a", "opus", "flac", "wav"];

fn is_link(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("http://") || s.starts_with("https://")) && !s.contains(char::is_whitespace) && s.len() > 10
}

impl AddUrl {
    pub fn new(clip: String, s: &Settings) -> Self {
        let mut a = AddUrl {
            url: clip,
            mode: s.default_mode.clone(),
            quality: s.video_quality.clone(),
            audio_format: s.audio_format.clone(),
            status: String::new(),
            focused: false,
            look: Arc::new(Mutex::new(Look::Idle)),
            generation: 0,
            looked_at: String::new(),
            changed_at: None,
        };
        // A link on the clipboard is read at once, as version 6 did.
        if is_link(&a.url) {
            a.changed_at = Some(Instant::now() - Duration::from_secs(1));
        }
        a
    }

    /// Read the link: a video page with yt-dlp, a file by asking its server.
    fn analyze(&mut self, ctx: &egui::Context) {
        let url = self.url.trim().to_string();
        self.generation += 1;
        let generation = self.generation;
        self.looked_at = url.clone();
        self.changed_at = None;
        *self.look.lock().unwrap() = Look::Reading(generation);
        let look = self.look.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let item = Item { url: url.clone(), ..Default::default() };
            let file = crate::app::looks_like_file(&url) && !crate::engine::ytdlp::is_video_page(&url);
            let result = if file {
                crate::engine::http::probe(&url, &item).map(|p| Found {
                    title: p.name.unwrap_or_else(|| util::name_from_url(&url)),
                    size: p.total,
                    platform: crate::settings::host_of(&url),
                    file: true,
                    ..Default::default()
                })
            } else {
                match crate::engine::ytdlp::analyze(&item, &url) {
                    Ok(i) => Ok(Found {
                        title: i.title,
                        uploader: i.uploader,
                        platform: if i.extractor.is_empty() { crate::settings::host_of(&url) } else { i.extractor },
                        duration: i.duration,
                        size: i.size,
                        heights: i.heights,
                        thumbnail: i.thumbnail,
                        file: false,
                    }),
                    // Not a video yt-dlp knows: maybe a file after all.
                    Err(e) => match crate::engine::http::probe(&url, &item) {
                        Ok(p) if !p.content_type.contains("text/html") => Ok(Found {
                            title: p.name.unwrap_or_else(|| util::name_from_url(&url)),
                            size: p.total,
                            platform: crate::settings::host_of(&url),
                            file: true,
                            ..Default::default()
                        }),
                        _ => Err(e),
                    },
                }
            };
            let mut slot = look.lock().unwrap();
            // A newer link was typed meanwhile: this answer is old.
            if matches!(*slot, Look::Reading(g) if g == generation) {
                *slot = match result {
                    Ok(f) => Look::Done(f),
                    Err(e) => Look::Failed(e),
                };
            }
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Picked> {
        // Read 0.65 s after the link stops changing (version 6's auto-analyze).
        if let Some(t) = self.changed_at {
            if t.elapsed() >= Duration::from_millis(650) {
                if is_link(&self.url) && self.url.trim() != self.looked_at {
                    self.analyze(ctx);
                } else {
                    self.changed_at = None;
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        let found = match &*self.look.lock().unwrap() {
            Look::Done(f) => Some(f.clone()),
            _ => None,
        };
        let reading = matches!(*self.look.lock().unwrap(), Look::Reading(_));
        let failed = match &*self.look.lock().unwrap() {
            Look::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if reading {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        dialogs::window(ctx, "add-url", "Add a download", [W, H], false, winui::BG(), |ui, o| {
            let p = ui.painter().clone();
            winui::text(&p, o.x + 14.0, o.y + 26.0, "Address", winui::MUTED());
            let before = self.url.clone();
            let field = winui::text_field(ui, r(o, 76.0, 12.0, W - 76.0 - 110.0, 26.0), &mut self.url, "add-url-field", true);
            if !self.focused {
                field.request_focus();
                self.focused = true;
            }
            if self.url != before {
                self.changed_at = Some(Instant::now());
                self.status.clear();
            }
            let label = if reading { "Reading..." } else { "Analyze" };
            if winui::button(ui, r(o, W - 102.0, 12.0, 88.0, 26.0), label, if reading { ButtonKind::Disabled } else { ButtonKind::Normal }, false, None).clicked()
                && !reading
            {
                if is_link(&self.url) {
                    self.analyze(ui.ctx());
                } else {
                    self.status = "Type or paste a link that starts with http:// or https://".into();
                }
            }

            // What the link is.
            let card = r(o, 14.0, 50.0, W - 28.0, 120.0);
            p.rect_filled(card, winui::PANEL, winui::FIELD());
            p.rect_stroke(card, winui::PANEL, Stroke::new(1.0_f32, winui::pal().border_soft), StrokeKind::Inside);
            let pic = Rect::from_min_size(card.min + vec2(10.0, 10.0), vec2(178.0, 100.0));
            p.rect_filled(pic, winui::CONTROL, winui::pal().picture);
            let tx = pic.max.x + 14.0;
            let right = card.max.x - 10.0;
            match (&found, reading, &failed) {
                (Some(f), _, _) => {
                    match super::preview::web(ui.ctx(), &f.thumbnail) {
                        Some(tex) => {
                            let size = tex.size_vec2();
                            let s = (pic.width() / size.x).min(pic.height() / size.y);
                            let k = crate::motion::appear(ui.ctx(), egui::Id::new(("pic-in", tex.id())), crate::motion::APPEAR);
                            egui::Image::new((tex.id(), size)).corner_radius(4).tint(egui::Color32::WHITE.gamma_multiply(k)).paint_at(ui, Rect::from_center_size(pic.center(), size * s));
                        }
                        None => {
                            let icon = if f.file { crate::icons::Icon::of_category(util::Category::of(&f.title)) } else { crate::icons::Icon::Video };
                            icon.image(true).paint_at(ui, Rect::from_center_size(pic.center(), vec2(40.0, 40.0)));
                        }
                    }
                    let title = if f.title.is_empty() { "(no title)" } else { &f.title };
                    winui::fit(ui, &p, tx, card.min.y + 28.0, title, winui::TEXT(), right, "au-title");
                    let mut meta = Vec::new();
                    if !f.uploader.is_empty() {
                        meta.push(f.uploader.clone());
                    }
                    if !f.platform.is_empty() {
                        meta.push(f.platform.clone());
                    }
                    if f.duration > 0.0 {
                        meta.push(util::duration(f.duration));
                    }
                    winui::fit(ui, &p, tx, card.min.y + 48.0, &meta.join("  ·  "), winui::MUTED(), right, "au-meta");
                    let size = match f.size {
                        Some(s) => format!("Size: {}", util::size(s)),
                        None => "Size: worked out while it downloads".into(),
                    };
                    winui::text(&p, tx, card.min.y + 68.0, &size, winui::MUTED());
                    let ready = if f.file { "Ready: a file" } else { "Ready to download" };
                    winui::text(&p, tx, card.min.y + 98.0, ready, winui::SUCCESS());
                }
                (None, true, _) => {
                    winui::text(&p, tx, card.min.y + 40.0, "Reading the link...", winui::STATUS_BLUE());
                    winui::text(&p, tx, card.min.y + 60.0, "Title, qualities and size appear here.", winui::MUTED());
                    ui.ctx().request_repaint_after(Duration::from_millis(120));
                }
                (None, false, Some(e)) => {
                    crate::icons::Icon::Video.image(false).paint_at(ui, Rect::from_center_size(pic.center(), vec2(40.0, 40.0)));
                    winui::text(&p, tx, card.min.y + 40.0, "Couldn't read this link", winui::ERROR());
                    winui::fit(ui, &p, tx, card.min.y + 60.0, e, winui::MUTED(), right, "au-err");
                    winui::text(&p, tx, card.min.y + 84.0, "Download still tries it.", winui::MUTED());
                }
                _ => {
                    crate::icons::Icon::Video.image(false).paint_at(ui, Rect::from_center_size(pic.center(), vec2(40.0, 40.0)));
                    winui::text(&p, tx, card.min.y + 40.0, "Paste a link: it is read at once.", winui::MUTED());
                    winui::fit(ui, &p, tx, card.min.y + 60.0, "YouTube, Instagram, Facebook, TikTok, X... or any file link.", winui::MUTED(), right, "au-hint");
                }
            }

            // How to download it.
            let file = found.as_ref().is_some_and(|f| f.file);
            let y = 196.0;
            winui::text(&p, o.x + 14.0, o.y + y + 4.0, "Download", winui::label_color(!file));
            if winui::radio(ui, o + vec2(90.0, y - 3.5), self.mode == "Video", "Video", !file) {
                self.mode = "Video".into();
            }
            if winui::radio(ui, o + vec2(160.0, y - 3.5), self.mode == "Audio", "Audio only", !file) {
                self.mode = "Audio".into();
            }
            if self.mode == "Video" {
                let mut items: Vec<String> = vec!["Best available".into()];
                match found.as_ref().filter(|f| !f.heights.is_empty()) {
                    Some(f) => items.extend(f.heights.iter().map(|h| format!("{h}p"))),
                    None => items.extend(QUALITIES[1..].iter().map(|q| q.to_string())),
                }
                if !items.contains(&self.quality) {
                    self.quality = "Best available".into();
                }
                let at = items.iter().position(|q| *q == self.quality).unwrap_or(0);
                let list: Vec<&str> = items.iter().map(String::as_str).collect();
                winui::text(&p, o.x + 290.0, o.y + y + 4.0, "Quality", winui::label_color(!file));
                if let Some(i) = winui::combo_light(ui, r(o, 345.0, y - 8.0, 140.0, 24.0), &list, at, !file, "add-url-q") {
                    self.quality = items[i].clone();
                }
            } else {
                let at = FORMATS.iter().position(|f| *f == self.audio_format).unwrap_or(0);
                winui::text(&p, o.x + 290.0, o.y + y + 4.0, "Format", winui::label_color(!file));
                if let Some(i) = winui::combo_light(ui, r(o, 345.0, y - 8.0, 140.0, 24.0), &FORMATS, at, !file, "add-url-a") {
                    self.audio_format = FORMATS[i].to_string();
                }
            }
            winui::text(&p, o.x + 90.0, o.y + 236.0, "Download puts it in the list and starts it at once.", winui::MUTED());

            if !self.status.is_empty() {
                winui::fit(ui, &p, o.x + 14.0, o.y + H - 54.0, &self.status, winui::ERROR(), o.x + W - 14.0, "au-status");
            }
            let ok = winui::button(ui, r(o, W - 236.0, H - 40.0, 126.0, 28.0), "Download", ButtonKind::Accent, false, None);
            let cancel = winui::button(ui, r(o, W - 102.0, H - 40.0, 88.0, 28.0), "Cancel", ButtonKind::Normal, false, None);
            if cancel.clicked() || winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if ok.clicked() || winui::enter_pressed(ui) {
                let url = self.url.trim().to_string();
                if !is_link(&url) {
                    self.status = "Type or paste a link that starts with http:// or https://".into();
                    return Outcome::Open;
                }
                let f = found.clone().filter(|_| self.looked_at == url).unwrap_or_default();
                return Outcome::Done(Picked {
                    url,
                    mode: if f.file { "Video".into() } else { self.mode.clone() },
                    quality: self.quality.clone(),
                    audio_format: self.audio_format.clone(),
                    title: f.title,
                    thumbnail: f.thumbnail,
                    size: f.size,
                    file: f.file,
                });
            }
            Outcome::Open
        })
    }
}

impl Kind {
    pub fn of_picked(file: bool, url: &str) -> Kind {
        if file {
            Kind::File
        } else if url.to_lowercase().contains(".m3u8") {
            Kind::Hls
        } else {
            Kind::Video
        }
    }
}
