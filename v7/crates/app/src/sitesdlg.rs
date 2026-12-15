//! Tasks → Per-site settings: a site's own save folder and the sites whose finished downloads
//! show no Download complete window (sites.rs), typed as Media Downloader 6 had them.

use egui::Pos2;

use crate::dialogs::{Outcome, window};
use crate::winui::{self, ButtonKind, r};

const W: f32 = 560.0;
const H: f32 = 420.0;

/// What OK keeps.
pub struct Saved {
    pub folders: Vec<(String, String)>,
    pub quiet: Vec<String>,
}

pub struct SitesDialog {
    folders: String,
    quiet: String,
}

impl SitesDialog {
    pub fn new(folders: &[(String, String)], quiet: &[String]) -> Self {
        SitesDialog {
            folders: crate::sites::folders_text(folders),
            quiet: crate::sites::quiet_text(quiet),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Saved> {
        window(
            ctx,
            "sites",
            // i18n: title of the window with each site's own save folder and Download complete choice
            "Per-site settings",
            [W, H],
            false,
            winui::BG(),
            |ui, o: Pos2| {
                let p = ui.painter().clone();
                let (ink, muted) = (winui::TEXT(), winui::MUTED());
                winui::text(
                    &p,
                    o.x + 16.0,
                    o.y + 22.0,
                    // i18n: Per-site settings: label of the box of sites and their folders
                    crate::i18n::t("Save each site's downloads to its own folder:"),
                    ink,
                );
                winui::paragraph(
                    &p,
                    o.x + 16.0,
                    o.y + 40.0,
                    // i18n: Per-site settings: how to type a site's folder; keep "=>" as it is
                    crate::i18n::t(
                        "One a line: site => folder, for example  youtube.com => D:\\Videos\\YouTube  (its subdomains too).",
                    ),
                    muted,
                    o.x + W - 16.0,
                    14.0,
                );
                winui::multiline_light(ui, r(o, 16.0, 62.0, W - 32.0, 150.0), &mut self.folders, "sites-folders", true);
                if winui::button(ui, r(o, W - 146.0, 218.0, 130.0, 23.0), "Add a folder...", ButtonKind::Normal, false, None)
                    .clicked()
                {
                    let title = crate::i18n::t("A site's folder").to_owned();
                    winui::start_pick(ui.ctx(), "sites-folder", move || {
                        winui::file_dialog(&title).pick_folder()
                    });
                }
                if let Some(dir) = winui::picked(ui.ctx(), "sites-folder") {
                    if !self.folders.is_empty() && !self.folders.ends_with('\n') {
                        self.folders.push('\n');
                    }
                    self.folders.push_str(&format!("example.com => {}", dir.display()));
                }
                winui::text(
                    &p,
                    o.x + 16.0,
                    o.y + 262.0,
                    // i18n: Per-site settings: label of the box of sites whose finished downloads don't bring up Download complete
                    crate::i18n::t("Don't show the Download complete window for these sites:"),
                    ink,
                );
                winui::text(
                    &p,
                    o.x + 16.0,
                    o.y + 280.0,
                    // i18n: Per-site settings: how to type the sites
                    crate::i18n::t("Separated by commas or lines, for example  pornhub.com, xvideos.com"),
                    muted,
                );
                winui::multiline_light(ui, r(o, 16.0, 288.0, W - 32.0, 74.0), &mut self.quiet, "sites-quiet", true);
                winui::etched_h(&p, o.x + 16.0, o.y + H - 46.0, W - 32.0);
                let placed =
                    winui::buttons_to_right(&p, W - 18.0, 8.0, &[("OK", 90.0), ("Cancel", 90.0)], 200.0);
                let ok = winui::button(ui, r(o, placed[0].0, H - 36.0, placed[0].1, 25.0), "OK", ButtonKind::Default, false, None);
                let cancel =
                    winui::button(ui, r(o, placed[1].0, H - 36.0, placed[1].1, 25.0), "Cancel", ButtonKind::Normal, false, None);
                if ok.clicked() {
                    Outcome::Done(Saved {
                        folders: crate::sites::parse_folders(&self.folders),
                        quiet: crate::sites::parse_quiet(&self.quiet),
                    })
                } else if cancel.clicked() || winui::escape_pressed(ui) {
                    Outcome::Closed
                } else {
                    Outcome::Open
                }
            },
        )
    }
}
