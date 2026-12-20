//! How to add the Download button to a browser: the extension's folder, and the three steps.

use crate::dialogs::{self, Outcome};
use crate::server::Server;
use crate::winui::{self, ButtonKind, r};

#[derive(Default)]
pub struct BrowserHelp {
    /// What was copied, and when: its button says so for two seconds.
    copied: Option<(&'static str, std::time::Instant)>,
}

const W: f32 = 560.0;
const H: f32 = 330.0;

impl BrowserHelp {
    pub fn show(&mut self, ctx: &egui::Context, server: Option<&Server>) -> Outcome<()> {
        let dir = crate::paths::extension_dir();
        dialogs::window(ctx, "browser-help", "Browser integration", [W, H], false, winui::BG(), |ui, o| {
            let p = ui.painter().clone();
            winui::text_bold(&p, o.x + 16.0, o.y + 26.0, "Add the Download button to Chrome, Edge, Brave or Opera", winui::TEXT());
            let steps = [
                "1.  Open the browser's extensions page (the button below copies its address).",
                "2.  Turn on \"Developer mode\" (top right).",
                "3.  Click \"Load unpacked\" and choose this folder:",
            ];
            let mut y = 56.0;
            for s in steps {
                winui::text(&p, o.x + 16.0, o.y + y, s, winui::TEXT());
                y += 22.0;
            }
            winui::readonly_field(ui, r(o, 34.0, y - 12.0, W - 150.0, 23.0), &dir.display().to_string(), "ext-dir");
            if winui::button(ui, r(o, W - 108.0, y - 12.0, 92.0, 24.0), "Open folder", ButtonKind::Normal, false, None).clicked() {
                #[cfg(windows)]
                crate::win::open(&dir);
            }
            y += 34.0;
            for line in [
                "Then a Download button shows on videos on every site (Instagram chats too),",
                "the right-click menu has \"Download with Media Downloader\", and file links",
                "(zip, exe, pdf...) come here instead of the browser's own downloads.",
            ] {
                winui::text(&p, o.x + 16.0, o.y + y, line, winui::MUTED());
                y += 18.0;
            }
            y += 10.0;
            let (state, color) = match server {
                None => ("The app couldn't open its browser connection (ports 47720-47729 are busy).".to_string(), winui::ERROR()),
                Some(s) => {
                    let seen = s.seen.load(std::sync::atomic::Ordering::SeqCst);
                    if seen > 0 && crate::util::now() - seen < 600 {
                        ("The extension is connected.".to_string(), winui::SUCCESS())
                    } else {
                        (format!("Waiting for the extension (port {}).", s.port), winui::MUTED())
                    }
                }
            };
            winui::text(&p, o.x + 16.0, o.y + y, &state, color);
            for (x, w, address) in [(16.0, 190.0, "chrome://extensions"), (214.0, 170.0, "edge://extensions")] {
                let copied = self.copied.is_some_and(|(a, at)| a == address && at.elapsed().as_secs_f32() < 2.0);
                let label = if copied { "Copied".to_string() } else { format!("Copy {address}") };
                if copied {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
                if winui::button(ui, r(o, x, H - 40.0, w, 28.0), &label, ButtonKind::Normal, false, None).clicked() {
                    #[cfg(windows)]
                    crate::win::set_clipboard_text(address);
                    self.copied = Some((address, std::time::Instant::now()));
                }
            }
            let close = winui::button(ui, r(o, W - 100.0, H - 40.0, 88.0, 28.0), "Close", ButtonKind::Default, false, None);
            if close.clicked() || winui::escape_pressed(ui) {
                return Outcome::Done(());
            }
            Outcome::Open
        })
    }
}
