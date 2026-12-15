//! Options: version 6's few, simple settings, on tabs.

use crate::dialogs::{self, Outcome};
use crate::settings::{QUALITIES, Settings};
use crate::winui::{self, ButtonKind, r};

pub struct Options {
    s: Settings,
    tab: usize,
    connections_text: String,
    max_text: String,
}

const W: f32 = 600.0;
const H: f32 = 470.0;
const TABS: [&str; 5] = ["General", "Downloads", "Site folders", "Video", "Browser"];

impl Options {
    pub fn new(s: &Settings) -> Self {
        Options { connections_text: s.connections.to_string(), max_text: s.max_concurrent_downloads.to_string(), s: s.clone(), tab: 0 }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Box<Settings>> {
        dialogs::window(ctx, "options", "Options", [W, H], false, winui::BG(), |ui, o| {
            winui::tabs(ui, o, 10.0, &TABS, &mut self.tab);
            let page = r(o, 10.0, 34.0, W - 20.0, H - 84.0);
            let p = ui.painter().clone();
            winui::tab_page(&p, page);
            let x = 28.0;
            let mut y = 60.0;
            let s = &mut self.s;
            match self.tab {
                0 => {
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.start_with_windows, "Start Media Downloader when Windows starts", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.close_to_tray, "The close button keeps the app in the notification area (tray)", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.confirm_before_exit, "Ask before exiting", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.auto_check_updates, "Check for updates automatically", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.ask_redownload, "Ask before downloading a file that was downloaded before", true);
                    y += 44.0;
                    // The look: tried at once, kept with OK, undone with Cancel.
                    use crate::ui::theme::THEMES;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Theme", winui::TEXT());
                    let at = THEMES.iter().position(|t| *t == s.theme).unwrap_or(0);
                    if let Some(i) = winui::combo_light(ui, r(o, x + 110.0, y - 8.0, 170.0, 24.0), &THEMES, at, true, "opt-theme") {
                        s.theme = THEMES[i].to_string();
                        crate::ui::theme::set(ui.ctx(), &s.theme);
                    }
                    winui::text(&p, o.x + x + 292.0, o.y + y + 4.0, "Light, Dark, Monochrome, Neon, Inverse...", winui::MUTED());
                    y += 30.0;
                    let swatch = crate::ui::theme::palette_of(&s.theme);
                    for (n, col) in [swatch.bg, swatch.list, swatch.accent, swatch.select, swatch.text, swatch.bar_top].into_iter().enumerate() {
                        let rc = r(o, x + 110.0 + n as f32 * 30.0, y - 6.0, 24.0, 16.0);
                        p.rect_filled(rc, egui::CornerRadius::same(3), col);
                        p.rect_stroke(rc, egui::CornerRadius::same(3), egui::Stroke::new(1.0_f32, winui::pal().border), egui::StrokeKind::Inside);
                    }
                }
                1 => {
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Download folder", winui::TEXT());
                    winui::text_field(ui, r(o, x + 110.0, y - 8.0, W - 2.0 * x - 200.0, 24.0), &mut s.download_dir, "opt-dir", true);
                    if winui::button(ui, r(o, W - x - 80.0, y - 8.0, 80.0, 24.0), "Browse...", ButtonKind::Normal, false, None).clicked() {
                        let from = s.download_dir.clone();
                        winui::start_pick(ui.ctx(), "opt-dir", move || winui::file_dialog("Download folder").set_directory(&from).pick_folder());
                    }
                    if let Some(d) = winui::picked(ui.ctx(), "opt-dir") {
                        s.download_dir = d.display().to_string();
                    }
                    y += 34.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.sort_by_type, "Put each file type in its own folder (Video, Music, Compressed, Documents, Programs)", true);
                    y += 34.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.capture_dialog, "Show \"Download file info\" (name and folder) before a download starts", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.show_progress, "Show the progress window while a download runs", true);
                    y += 26.0;
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.show_complete, "Show \"Download complete\" when a download finishes", true);
                    if s.complete_snoozed_until > crate::util::now() {
                        if winui::link(ui, o.x + x + 380.0, o.y + y + 11.0, "Snoozed: show again now") {
                            s.complete_snoozed_until = 0;
                        }
                    }
                    y += 34.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Connections per download", winui::TEXT());
                    winui::text_field(ui, r(o, x + 170.0, y - 8.0, 50.0, 24.0), &mut self.connections_text, "opt-conn", true);
                    winui::text(&p, o.x + x + 230.0, o.y + y + 4.0, "(1 to 16; 8 is IDM's)", winui::MUTED());
                    y += 32.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Downloads at the same time", winui::TEXT());
                    winui::text_field(ui, r(o, x + 170.0, y - 8.0, 50.0, 24.0), &mut self.max_text, "opt-max", true);
                    winui::text(&p, o.x + x + 230.0, o.y + y + 4.0, "(the others wait)", winui::MUTED());
                    y += 34.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "No \"Download complete\" for these sites:", winui::TEXT());
                    y += 12.0;
                    winui::text_field(ui, r(o, x, y, W - 2.0 * x, 24.0), &mut s.quiet_done_sites, "opt-quiet", true);
                    y += 30.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Sites separated by commas: youtube.com, facebook.com", winui::MUTED());
                }
                2 => {
                    winui::text(&p, o.x + x, o.y + y, "A folder (and a video quality) for a site's downloads, one per line:", winui::TEXT());
                    y += 8.0;
                    winui::text_area(ui, r(o, x, y, W - 2.0 * x, 190.0), &mut s.folder_rules, "opt-rules");
                    y += 206.0;
                    for line in [
                        "youtube.com => D:\\Videos\\YouTube | 1080p",
                        "facebook.com => D:\\Videos\\Facebook",
                        "instagram.com | 720p",
                    ] {
                        winui::text(&p, o.x + x, o.y + y, line, winui::MUTED());
                        y += 18.0;
                    }
                    y += 8.0;
                    let n = s.capture_dirs.len();
                    if n > 0 {
                        winui::text(&p, o.x + x, o.y + y, &format!("{n} folders remembered from \"Download file info\""), winui::TEXT());
                        if winui::button(ui, r(o, W - x - 110.0, y - 14.0, 110.0, 24.0), "Forget them", ButtonKind::Normal, false, None).clicked() {
                            s.capture_dirs.clear();
                        }
                    }
                }
                3 => {
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Download videos as", winui::TEXT());
                    if winui::radio(ui, o + egui::vec2(x + 140.0, y - 6.0), s.default_mode == "Video", "Video", true) {
                        s.default_mode = "Video".into();
                    }
                    if winui::radio(ui, o + egui::vec2(x + 210.0, y - 6.0), s.default_mode == "Audio", "Audio only", true) {
                        s.default_mode = "Audio".into();
                    }
                    y += 34.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Video quality", winui::TEXT());
                    let at = QUALITIES.iter().position(|q| *q == s.video_quality).unwrap_or(0);
                    if let Some(i) = winui::combo_light(ui, r(o, x + 140.0, y - 8.0, 150.0, 24.0), &QUALITIES, at, true, "opt-q") {
                        s.video_quality = QUALITIES[i].to_string();
                    }
                    y += 34.0;
                    let formats = ["mp3", "m4a", "opus", "flac", "wav"];
                    winui::text(&p, o.x + x, o.y + y + 4.0, "Audio format", winui::TEXT());
                    let at = formats.iter().position(|f| *f == s.audio_format).unwrap_or(0);
                    if let Some(i) = winui::combo_light(ui, r(o, x + 140.0, y - 8.0, 150.0, 24.0), &formats, at, true, "opt-a") {
                        s.audio_format = formats[i].to_string();
                    }
                    y += 40.0;
                    let v = crate::engine::tools::ytdlp_version().unwrap_or_else(|| "not installed yet (it is fetched at the first video)".into());
                    winui::text(&p, o.x + x, o.y + y, &format!("yt-dlp: {v}"), winui::MUTED());
                    y += 20.0;
                    let f = crate::engine::tools::ffmpeg_here().map(|p| p.display().to_string()).unwrap_or_else(|| "not installed yet (fetched when needed)".into());
                    winui::fit(ui, &p, o.x + x, o.y + y, &format!("ffmpeg: {f}"), winui::MUTED(), o.x + W - x, "opt-ff");
                    y += 26.0;
                    if winui::button(ui, r(o, x, y - 8.0, 170.0, 26.0), "Update yt-dlp now", ButtonKind::Normal, false, None).clicked() {
                        std::thread::spawn(|| {
                            let v = crate::engine::tools::ytdlp_latest().ok();
                            let _ = crate::engine::tools::install_ytdlp(v);
                        });
                    }
                }
                _ => {
                    winui::checkbox(ui, o + egui::vec2(x, y), &mut s.extension_capture, "Take over the browser's own downloads (zip, exe, pdf, mp4...)", true);
                    y += 26.0;
                    winui::text(&p, o.x + x + 19.0, o.y + y + 4.0, "Alt+click a link to let the browser download it itself.", winui::MUTED());
                    y += 30.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "The Download button on videos and the right-click menu always work.", winui::TEXT());
                    y += 30.0;
                    winui::text(&p, o.x + x, o.y + y + 4.0, "To add the extension to Chrome, Edge or Brave: Browsers on the toolbar.", winui::TEXT());
                }
            }
            let ok = winui::button(ui, r(o, W - 196.0, H - 40.0, 88.0, 26.0), "OK", ButtonKind::Default, false, None);
            let cancel = winui::button(ui, r(o, W - 100.0, H - 40.0, 88.0, 26.0), "Cancel", ButtonKind::Normal, false, None);
            if cancel.clicked() || winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if ok.clicked() {
                let mut s = self.s.clone();
                s.connections = self.connections_text.trim().parse().unwrap_or(s.connections).clamp(1, 16);
                s.max_concurrent_downloads = self.max_text.trim().parse().unwrap_or(s.max_concurrent_downloads).clamp(1, 10);
                return Outcome::Done(Box::new(s));
            }
            Outcome::Open
        })
    }
}
