//! About, and updates.

use crate::dialogs::{self, Outcome};
use crate::update::{State, Updater};
use crate::winui::{self, ButtonKind, r};

const W: f32 = 460.0;
const H: f32 = 250.0;

pub fn show(ctx: &egui::Context, up: &mut Updater) -> Outcome<()> {
    let state = up.get();
    dialogs::window(ctx, "about", "About Media Downloader", [W, H], false, winui::BG(), |ui, o| {
        let p = ui.painter().clone();
        egui::Image::new(egui::include_image!("../../assets/mdm-48.png")).paint_at(ui, r(o, 16.0, 16.0, 48.0, 48.0));
        winui::text_bold(&p, o.x + 78.0, o.y + 34.0, &format!("Media Downloader {}", crate::VERSION), winui::TEXT());
        winui::text(&p, o.x + 78.0, o.y + 52.0, "A small, fast download manager. Free software (GPL 3).", winui::MUTED());
        if winui::link(ui, o.x + 78.0, o.y + 72.0, "github.com/umar-vai/Media-Downloader") {
            #[cfg(windows)]
            crate::win::open_url("https://github.com/umar-vai/Media-Downloader");
        }
        let (line, color) = match &state {
            State::Idle => ("".to_string(), winui::MUTED()),
            State::Checking => ("Checking for updates...".to_string(), winui::MUTED()),
            State::UpToDate => ("This is the newest version.".to_string(), winui::SUCCESS()),
            State::Available { version, .. } => (format!("Version {version} is out."), winui::STATUS_BLUE()),
            State::Downloading(s) => (s.clone(), winui::MUTED()),
            State::Installing => ("Installing: the app restarts in a moment.".to_string(), winui::MUTED()),
            State::Failed(e) => (e.clone(), winui::ERROR()),
        };
        winui::fit(ui, &p, o.x + 16.0, o.y + 112.0, &line, color, o.x + W - 16.0, "about-state");
        if let State::Available { notes, .. } = &state {
            let mut y = 132.0;
            for l in notes.lines().filter(|l| !l.trim().is_empty()).take(4) {
                winui::fit(ui, &p, o.x + 16.0, o.y + y, l.trim(), winui::MUTED(), o.x + W - 16.0, ("note", l));
                y += 16.0;
            }
        }
        match &state {
            State::Available { .. } => {
                if winui::button(ui, r(o, W - 300.0, H - 40.0, 190.0, 26.0), "Download and install", ButtonKind::Accent, false, None).clicked() {
                    up.install();
                }
            }
            State::Checking | State::Downloading(_) | State::Installing => {}
            _ => {
                if winui::button(ui, r(o, W - 260.0, H - 40.0, 150.0, 26.0), "Check for updates", ButtonKind::Normal, false, None).clicked() {
                    up.check(true);
                }
            }
        }
        let close = winui::button(ui, r(o, W - 100.0, H - 40.0, 88.0, 26.0), "Close", ButtonKind::Default, false, None);
        if close.clicked() || winui::escape_pressed(ui) {
            return Outcome::Done(());
        }
        Outcome::Open
    })
}
