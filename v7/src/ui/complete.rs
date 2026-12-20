//! "Download complete", version 7's window (IDM's): the size and how long it took, the address
//! and where the file is, Open / Open with / Open folder / Close, a handle to drag the file into
//! a folder or a chat, "Don't show this dialog again" and Snooze.
//! The same window says "Already downloaded" when a new download's file is in its folder
//! already: Open / Open folder / Download again / Close, and nothing is downloaded.

use std::path::PathBuf;

use egui::{Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use crate::app::NewDownload;
use crate::dialogs::{self, Outcome};
use crate::icons::Icon;
use crate::model::Item;
use crate::motion;
use crate::util;
use crate::winui::{self, ButtonKind, r};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnoozeFor {
    HalfHour,
    Hour,
    EightHours,
    Restart,
}

impl SnoozeFor {
    pub const ALL: [SnoozeFor; 4] = [SnoozeFor::HalfHour, SnoozeFor::Hour, SnoozeFor::EightHours, SnoozeFor::Restart];
    pub const LABELS: [&'static str; 4] = ["For 30 minutes", "For 1 hour", "For 8 hours", "Until Media Downloader restarts"];
    pub fn seconds(self) -> Option<i64> {
        match self {
            SnoozeFor::HalfHour => Some(1800),
            SnoozeFor::Hour => Some(3600),
            SnoozeFor::EightHours => Some(8 * 3600),
            SnoozeFor::Restart => None,
        }
    }
}

pub struct Complete {
    pub id: u64,
    pub url: String,
    pub path: PathBuf,
    pub size: u64,
    pub dont_show: bool,
    pub snooze: Option<SnoozeFor>,
    pub moved_to: Option<PathBuf>,
    active_ms: u64,
    average: Option<f64>,
    seen: bool,
    snooze_open: bool,
    /// "Already downloaded": the download asked for, kept for "Download again".
    pub already: Option<Box<NewDownload>>,
    /// "Download again" was pressed.
    pub again: bool,
}

/// The tick on the folder: the one moment of a download worth a flourish. The disc grows in, then
/// the tick is drawn.
fn done_mark(ui: &egui::Ui, at: egui::Pos2, id: u64) {
    let x = motion::appear(ui.ctx(), egui::Id::new(("done-disc", id)), 0.25);
    let drawn = if motion::reduced() { 1.0 } else { (motion::appear(ui.ctx(), egui::Id::new(("done-tick", id)), 0.5) * 1.6 - 0.6).clamp(0.0, 1.0) };
    let size = if motion::reduced() { 1.0 } else { 0.9 + 0.1 * x };
    let mut p = ui.painter().clone();
    p.multiply_opacity(x);
    p.circle(at, 8.0 * size, winui::SUCCESS(), Stroke::new(2.0_f32, winui::BG()));
    let ink = Stroke::new(1.7_f32, crate::ui::theme::ink_on(winui::SUCCESS()));
    let (a, b, c) = (at + vec2(-3.5, 0.2), at + vec2(-1.0, 2.7), at + vec2(3.7, -2.5));
    // The short stroke is a third of the way.
    let mut line = vec![a, a + (b - a) * (drawn * 3.0).min(1.0)];
    if drawn > 1.0 / 3.0 {
        line.push(b + (c - b) * ((drawn * 3.0 - 1.0) / 2.0));
    }
    p.add(egui::Shape::line(line, ink));
}

const W: f32 = 455.0;
const H: f32 = 222.0;

impl Complete {
    pub fn of(i: &Item) -> Self {
        Complete {
            id: i.id,
            url: i.url.clone(),
            path: util::existing_file(&i.path()).unwrap_or_else(|| i.path()),
            size: i.size.unwrap_or(i.downloaded),
            dont_show: false,
            snooze: None,
            moved_to: None,
            active_ms: i.active_ms,
            average: i.average_rate(),
            seen: false,
            snooze_open: false,
            already: None,
            again: false,
        }
    }

    /// "Already downloaded": `path` is this download's file, in its folder already.
    pub fn already(path: PathBuf, nd: NewDownload) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 62);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Complete {
            // Not an item of the list: an id of its own for the window.
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            url: if nd.page_url.is_empty() { nd.url.clone() } else { nd.page_url.clone() },
            path,
            size,
            dont_show: false,
            snooze: None,
            moved_to: None,
            active_ms: 0,
            average: None,
            seen: false,
            snooze_open: false,
            already: Some(Box::new(nd)),
            again: false,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, nth: usize) -> Outcome<()> {
        let id = format!("complete-{}", self.id);
        // Above every program's window until it is clicked once, as IDM's.
        let topmost = !self.seen;
        let already = self.already.is_some();
        let title = if already { "Already downloaded" } else { "Download complete" };
        dialogs::window_ex(ctx, &id, title, [W, H], true, winui::BG(), nth, topmost, |ui, o| {
            if ui.input(|i| i.pointer.any_pressed()) {
                self.seen = true;
            }
            let p = ui.painter().clone();
            Icon::FolderOpen.image(true).paint_at(ui, r(o, 10.0, 11.0, 32.0, 32.0));
            if !already {
                done_mark(ui, o + vec2(37.0, 37.0), self.id);
            }
            winui::text_bold(&p, o.x + 51.0, o.y + 22.0, title, winui::TEXT());
            let line = if already {
                format!("This file is in the folder already: {} ({} Bytes)", util::size(self.size), util::integer(self.size))
            } else {
                format!("Downloaded {} ({} Bytes)", util::size(self.size), util::integer(self.size))
            };
            winui::fit(ui, &p, o.x + 51.0, o.y + 38.0, &line, winui::TEXT(), o.x + W - 11.0, ("line", self.id));
            if already {
                winui::fit(ui, &p, o.x + 51.0, o.y + 53.0, "It was not downloaded again.", winui::MUTED(), o.x + W - 11.0, ("taken", self.id));
            } else if self.active_ms > 0 {
                let mut taken = format!("Time taken: {}", util::duration(self.active_ms as f64 / 1000.0));
                if let Some(a) = self.average {
                    taken.push_str(&format!(", average speed: {}", util::rate(a)));
                }
                winui::fit(ui, &p, o.x + 51.0, o.y + 53.0, &taken, winui::MUTED(), o.x + W - 11.0, ("taken", self.id));
            }
            winui::text(&p, o.x + 11.0, o.y + 76.0, "Address", winui::MUTED());
            winui::readonly_field(ui, r(o, 11.0, 82.0, W - 22.0, 23.0), &self.url, ("c-url", self.id));
            winui::text(&p, o.x + 11.0, o.y + 121.0, "Saved as", winui::MUTED());
            let shown = self.moved_to.clone().unwrap_or_else(|| self.path.clone());
            winui::readonly_field(ui, r(o, 11.0, 127.0, W - 22.0, 23.0), &shown.display().to_string(), ("c-path", self.id));

            let by = 161.0;
            let open = winui::button(ui, r(o, 12.0, by, 90.0, 24.0), "Open", ButtonKind::Default, false, None);
            // "Already downloaded": Download again takes Open with's place.
            let (with, again) = if already {
                (None, Some(winui::button(ui, r(o, 214.0, by, 120.0, 24.0), "Download again", ButtonKind::Normal, false, None)))
            } else {
                (Some(winui::button(ui, r(o, 108.0, by, 100.0, 24.0), "Open with...", ButtonKind::Normal, false, None)), None)
            };
            let folder_x = if already { 108.0 } else { 214.0 };
            let folder = winui::button(ui, r(o, folder_x, by, 100.0, 24.0), "Open folder", ButtonKind::Normal, false, None);
            let close = winui::button(ui, r(o, W - 102.0, by, 90.0, 24.0), "Close", ButtonKind::Normal, false, None);

            // The last row: don't show again, and Snooze (not for "Already downloaded").
            let snooze_rc = r(o, 214.0, 193.0, 90.0, 22.0);
            let sresp = if already {
                None
            } else {
                winui::checkbox(ui, o + vec2(14.0, 197.0), &mut self.dont_show, "Don't show this dialog again", true);
                Some(winui::button(ui, snooze_rc, "Snooze...", ButtonKind::Normal, false, None))
            };
            if sresp.as_ref().is_some_and(|s| s.clicked()) {
                self.snooze_open = !self.snooze_open;
            }
            if let (true, Some(sresp)) = (self.snooze_open, &sresp) {
                let area = egui::Area::new(egui::Id::new(("snooze", self.id)))
                    .order(egui::Order::Foreground)
                    .pivot(egui::Align2::LEFT_BOTTOM)
                    .fixed_pos(pos2(snooze_rc.min.x, snooze_rc.min.y - 3.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            for (i, label) in SnoozeFor::LABELS.iter().enumerate() {
                                if ui.button(*label).clicked() {
                                    self.snooze = Some(SnoozeFor::ALL[i]);
                                    self.snooze_open = false;
                                }
                            }
                        });
                    });
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    self.snooze_open = false;
                }
                if ui.input(|i| i.pointer.any_pressed()) && !area.response.hovered() && !sresp.hovered() {
                    self.snooze_open = false;
                }
            }

            // The drag handle: drag the file into a folder, a mail or a chat.
            let handle = r(o, W - 40.0, 191.0, 28.0, 24.0);
            let grip = ui.interact(handle, egui::Id::new(("drag-out", self.id)), Sense::click_and_drag()).on_hover_text("Drag the file into a folder or an app (Telegram, WhatsApp, a browser...)");
            if grip.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            let hot = motion::hover(ui.ctx(), grip.id, grip.hovered());
            p.rect_filled(handle, winui::CONTROL, motion::mix(winui::FIELD(), winui::pal().hover, hot));
            p.rect_stroke(handle, winui::CONTROL, Stroke::new(1.0_f32, motion::mix(winui::FIELD_EDGE(), winui::ACCENT(), hot)), StrokeKind::Inside);
            Icon::DragOut.image(true).paint_at(ui, Rect::from_center_size(handle.center(), vec2(16.0, 16.0)));
            if grip.drag_started() {
                #[cfg(windows)]
                crate::win::drag_files(std::slice::from_ref(&shown));
                if !shown.exists() {
                    self.moved_to = None;
                }
            }

            if self.snooze.is_some() {
                return Outcome::Done(());
            }
            if open.clicked() || winui::enter_pressed(ui) {
                #[cfg(windows)]
                crate::win::open(&shown);
                return Outcome::Done(());
            }
            if again.is_some_and(|a| a.clicked()) {
                self.again = true;
                return Outcome::Done(());
            }
            if with.is_some_and(|w| w.clicked()) {
                #[cfg(windows)]
                crate::win::open_with(&shown);
                return Outcome::Done(());
            }
            if folder.clicked() {
                #[cfg(windows)]
                crate::win::show_in_folder(&shown);
                return Outcome::Done(());
            }
            if close.clicked() || winui::escape_pressed(ui) {
                return Outcome::Done(());
            }
            Outcome::Open
        })
    }
}
