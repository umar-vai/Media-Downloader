//! A download's progress window, as IDM's and version 7's: the address, status, size, how much
//! is here, the speed, the time left, whether it can resume; the gliding bar; and under "Show
//! details" the segment bar (IDM's colours) with each connection's part.

use egui::{Align2, Color32, CornerRadius, Rect, Stroke, StrokeKind, pos2, vec2};

use crate::dialogs::{self, Outcome};
use crate::engine::Live;
use crate::glide::Glide;
use crate::model::{Item, Kind, Status};
use crate::util;
use crate::winui::{self, ButtonKind, r};

pub enum Action {
    None,
    Close,
    Hide,
    Pause,
    Resume,
    Cancel,
    Retry,
}

pub struct ProgressWin {
    pub id: u64,
    pub details: bool,
    pub failed: bool,
    /// "Show details" was pressed here: they fade in.
    opened: bool,
}

const W: f32 = 520.0;
const H: f32 = 250.0;
const H_DETAILS: f32 = 430.0;

/// IDM's segment bar, row by row top to bottom: (not here yet, here, a connection's start).
const SEG_ROWS: [(u32, u32, u32); 13] = [
    (0xfafafc, 0xbfc6f3, 0xf67566),
    (0xf7f8fa, 0xa4aae7, 0xf46a5e),
    (0xf5f6fa, 0x898edd, 0xf25e56),
    (0xf2f4f9, 0x7176d3, 0xef514c),
    (0xecf0f6, 0x686bcf, 0xea4240),
    (0xdbe0ee, 0x1a3cb7, 0xbb0205),
    (0xdce1f0, 0x0f43b8, 0xbe0205),
    (0xdee3f1, 0x1155bf, 0xc60b09),
    (0xdfe4f1, 0x1267c7, 0xd21913),
    (0xe1e5f1, 0x117acd, 0xde281b),
    (0xe2e7f3, 0x128ed6, 0xeb3724),
    (0xe4e8f4, 0x1aafe3, 0xf1462c),
    (0xe6e9f5, 0x2dd3f1, 0xf64f30),
];

fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl ProgressWin {
    pub fn new(id: u64, details: bool) -> Self {
        ProgressWin { id, details, failed: false, opened: false }
    }

    pub fn show(&mut self, ctx: &egui::Context, item: &Item, live: Option<&Live>, glide: &mut Glide) -> Action {
        let now = ctx.input(|i| i.time);
        let l = live.cloned().unwrap_or_else(|| Live {
            downloaded: item.downloaded,
            total: item.size,
            stage: match item.status {
                Status::Paused => "Stopped".into(),
                Status::Failed => format!("Error: {}", item.error),
                Status::Queued => "Waiting...".into(),
                _ => String::new(),
            },
            parts: item.parts.iter().map(|&(s, e, d)| crate::engine::Part { start: s, end: e, done: d, active: false, info: String::new() }).collect(),
            ..Default::default()
        });
        let parts: Vec<(u64, u64)> = l.parts.iter().map(|p| (p.start, p.done)).collect();
        let drawn = glide.step(now, l.downloaded, &parts, live.is_none());
        let total = l.total.filter(|t| *t > 0);
        let frac = total.map(|t| (drawn.done / t as f64).clamp(0.0, 1.0));
        // Joining the pieces (after the download) has a bar of its own, as IDM's merging.
        let joining = l.join.filter(|_| item.status == Status::Downloading);
        let title = match (joining, frac) {
            (Some(j), _) => format!("{:.0}% Joining {}", j * 100.0, item.name),
            (None, Some(f)) => format!("{:.0}% {}", f * 100.0, item.name),
            (None, None) => item.name.clone(),
        };
        let h = if self.details { H_DETAILS } else { H };
        let mut action = Action::None;
        let running = item.status == Status::Downloading;
        let out = dialogs::window_ex(ctx, &format!("progress-{}", self.id), &title, [W, h], true, winui::BG(), 0, false, |ui, o| {
            let p = ui.painter().clone();
            // The page.
            let page = r(o, 8.0, 8.0, W - 16.0, 176.0);
            winui::tab_page(&p, page);
            let mut y = 28.0;
            winui::fit(ui, &p, o.x + 20.0, o.y + y, &item.url, winui::MUTED(), o.x + W - 20.0, ("pg-url", self.id));
            y += 22.0;
            let status = if running {
                if l.stage.is_empty() { "Receiving data...".to_string() } else { l.stage.clone() }
            } else {
                match item.status {
                    Status::Complete => "Complete".into(),
                    Status::Failed => format!("Error: {}", item.error),
                    Status::Paused => "Stopped".into(),
                    Status::Queued => "Waiting...".into(),
                    _ => l.stage.clone(),
                }
            };
            let rows: [(&str, String, Color32); 6] = [
                ("Status", status, if item.status == Status::Failed { winui::ERROR() } else { winui::STATUS_BLUE() }),
                ("File size", total.map(|t| util::size(t)).unwrap_or_else(|| if item.kind == Kind::Hls { "(working it out)".into() } else { "(unknown)".into() }), winui::TEXT()),
                (
                    "Downloaded",
                    match frac {
                        Some(f) => format!("{}  ( {:.2} % )", util::size(drawn.done as u64), f * 100.0),
                        None => util::size(l.downloaded),
                    },
                    winui::TEXT(),
                ),
                ("Transfer rate", if running { util::rate(l.speed) } else { String::new() }, winui::TEXT()),
                (
                    "Time left",
                    match (total, running && l.speed > 1.0) {
                        (Some(t), true) => util::duration(t.saturating_sub(l.downloaded) as f64 / l.speed),
                        _ => String::new(),
                    },
                    winui::TEXT(),
                ),
                (
                    "Resume capability",
                    match l.resumable.or(item.resumable) {
                        Some(true) => "Yes".into(),
                        Some(false) => "No".into(),
                        None => String::new(),
                    },
                    winui::TEXT(),
                ),
            ];
            for (label, value, color) in rows {
                winui::text(&p, o.x + 20.0, o.y + y, label, winui::MUTED());
                winui::fit(ui, &p, o.x + 140.0, o.y + y, &value, color, o.x + W - 20.0, ("pg", label, self.id));
                y += 18.0;
            }
            // The bar.
            let bar = r(o, 20.0, 160.0, W - 40.0, 16.0);
            if let Some(j) = joining {
                winui::progress_bar(&p, bar, Some(j), now);
            } else if running {
                winui::progress_bar(&p, bar, frac.map(|f| f as f32), now);
            } else {
                // Standing still: the colour the list gives a stopped one.
                let c = if item.status == Status::Paused { winui::pal().warn } else { winui::pal().bar_bottom };
                winui::bar(&p, bar, 0.0, frac.unwrap_or(0.0) as f32, c);
            }

            // Buttons.
            let by = 196.0;
            let details_label = if self.details { "Hide details" } else { "Show details" };
            if winui::button(ui, r(o, 12.0, by, 120.0, 28.0), details_label, ButtonKind::Normal, false, None).clicked() {
                self.details = !self.details;
                self.opened = self.details;
                crate::motion::reset(ui.ctx(), egui::Id::new(("pg-details", self.id)));
            }
            match item.status {
                Status::Downloading | Status::Queued => {
                    if winui::button(ui, r(o, W - 220.0, by, 100.0, 28.0), "Pause", ButtonKind::Normal, false, None).clicked() {
                        action = Action::Pause;
                    }
                }
                Status::Paused => {
                    if winui::button(ui, r(o, W - 220.0, by, 100.0, 28.0), "Resume", ButtonKind::Default, false, None).clicked() {
                        action = Action::Resume;
                    }
                }
                Status::Failed => {
                    if winui::button(ui, r(o, W - 220.0, by, 100.0, 28.0), "Try again", ButtonKind::Default, false, None).clicked() {
                        action = Action::Retry;
                    }
                }
                Status::Complete => {}
            }
            let cancel_label = if item.status == Status::Failed || item.status == Status::Paused { "Close" } else { "Cancel" };
            if winui::button(ui, r(o, W - 112.0, by, 100.0, 28.0), cancel_label, ButtonKind::Normal, false, None).clicked() {
                action = if cancel_label == "Close" { Action::Close } else { Action::Cancel };
            }
            if winui::escape_pressed(ui) {
                action = Action::Hide;
            }

            if self.details {
                let mut p = p.clone();
                if self.opened {
                    p.multiply_opacity(crate::motion::appear(ui.ctx(), egui::Id::new(("pg-details", self.id)), crate::motion::APPEAR));
                }
                segment_bar(&p, r(o, 12.0, 232.0, W - 24.0, 13.0), total, &drawn.parts, &l);
                connections(&p, r(o, 12.0, 254.0, W - 24.0, h_details_table()), &l);
            }
            if drawn.busy && running {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
            } else if running {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
            Outcome::<()>::Open
        });
        if let Outcome::Closed = out {
            return Action::Hide;
        }
        action
    }
}

fn h_details_table() -> f32 {
    H_DETAILS - 254.0 - 10.0
}

/// IDM's segment bar: what is here in blue gradient, what isn't in pale, each connection's
/// start in red.
fn segment_bar(p: &egui::Painter, rc: Rect, total: Option<u64>, drawn: &[(u64, f64)], l: &Live) {
    p.rect_stroke(rc.expand(1.0), CornerRadius::ZERO, Stroke::new(1.0_f32, hex(0x656b7b)), StrokeKind::Inside);
    let w = rc.width() as f64;
    let rows = SEG_ROWS.len() as f32;
    let row_h = rc.height() / rows;
    let dark = winui::pal().dark;
    for (i, (missing, _, _)) in SEG_ROWS.iter().enumerate() {
        let y = rc.min.y + i as f32 * row_h;
        if dark {
            // IDM's pale rest of the bar glares in a dark window.
            p.rect_filled(rc, CornerRadius::ZERO, winui::pal().track);
            break;
        }
        p.rect_filled(Rect::from_min_size(pos2(rc.min.x, y), vec2(rc.width(), row_h + 0.5)), CornerRadius::ZERO, hex(*missing));
    }
    let Some(total) = total.filter(|t| *t > 0) else {
        // Unknown size (a video's stream): the whole bar as far as it got.
        return;
    };
    for (k, part) in l.parts.iter().enumerate() {
        let done = drawn.get(k).map(|d| d.1).unwrap_or(part.done as f64);
        let x0 = rc.min.x + (part.start as f64 / total as f64 * w) as f32;
        let x1 = rc.min.x + ((part.start as f64 + done) / total as f64 * w) as f32;
        if x1 > x0 {
            for (i, (_, here, _)) in SEG_ROWS.iter().enumerate() {
                let y = rc.min.y + i as f32 * row_h;
                p.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1.min(rc.max.x), y + row_h + 0.5)), CornerRadius::ZERO, hex(*here));
            }
        }
        if part.active {
            for (i, (_, _, start)) in SEG_ROWS.iter().enumerate() {
                let y = rc.min.y + i as f32 * row_h;
                p.rect_filled(Rect::from_min_max(pos2(x1, y), pos2((x1 + 2.0).min(rc.max.x), y + row_h + 0.5)), CornerRadius::ZERO, hex(*start));
            }
        }
    }
    if l.parts.is_empty() && l.downloaded > 0 {
        let x1 = rc.min.x + (l.downloaded as f64 / total as f64 * w) as f32;
        for (i, (_, here, _)) in SEG_ROWS.iter().enumerate() {
            let y = rc.min.y + i as f32 * row_h;
            p.rect_filled(Rect::from_min_max(pos2(rc.min.x, y), pos2(x1.min(rc.max.x), y + row_h + 0.5)), CornerRadius::ZERO, hex(*here));
        }
    }
}

/// The connections' table: N., Downloaded, Info.
fn connections(p: &egui::Painter, rc: Rect, l: &Live) {
    p.rect_filled(rc, winui::PANEL, winui::FIELD());
    p.rect_stroke(rc, winui::PANEL, Stroke::new(1.0_f32, winui::pal().border_soft), StrokeKind::Inside);
    let head = Rect::from_min_size(rc.min, vec2(rc.width(), 20.0));
    p.line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0_f32, winui::pal().border_soft));
    let cols = [(6.0, "N."), (50.0, "Downloaded"), (170.0, "Info")];
    for (x, t) in cols {
        p.text(pos2(rc.min.x + x, head.center().y), Align2::LEFT_CENTER, t, winui::font(), winui::MUTED());
    }
    let clip = p.with_clip_rect(rc.shrink(1.0));
    let mut y = head.max.y + 2.0;
    let mut n = 0;
    for part in l.parts.iter().filter(|p| p.active || !p.info.is_empty() || p.left() > 0) {
        n += 1;
        if y + 18.0 > rc.max.y {
            break;
        }
        clip.text(pos2(rc.min.x + 6.0, y + 9.0), Align2::LEFT_CENTER, n.to_string(), winui::font(), winui::TEXT());
        clip.text(pos2(rc.min.x + 50.0, y + 9.0), Align2::LEFT_CENTER, util::size(part.done), winui::font(), winui::TEXT());
        let info = if part.active { if part.info.is_empty() { "Receiving data..." } else { &part.info } } else if part.left() == 0 { "Done" } else { &part.info };
        clip.text(pos2(rc.min.x + 170.0, y + 9.0), Align2::LEFT_CENTER, winui::shorten(&clip, info, rc.width() - 180.0), winui::font(), winui::TEXT());
        y += 18.0;
    }
}
