//! The main window, as IDM's: the menu, the toolbar of big buttons, the categories on the left,
//! the download list with its gliding progress bars, and the status bar.

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::icons::Icon;
use crate::model::{Item, Kind, Status};
use crate::motion;
use crate::util::{self, Category};
use crate::winui::{self, ButtonKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Type(Category),
    Unfinished,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Col {
    Name,
    Size,
    Status,
    TimeLeft,
    Rate,
    Date,
    Site,
}

/// The columns, and how wide each is before anyone drags one.
const COLS: [(Col, &str, f32); 7] = [
    (Col::Name, "File name", 300.0),
    (Col::Size, "Size", 78.0),
    (Col::Status, "Status", 150.0),
    (Col::TimeLeft, "Time left", 78.0),
    (Col::Rate, "Transfer rate", 104.0),
    (Col::Date, "Last try", 118.0),
    (Col::Site, "Description", 150.0),
];

/// The name never gets narrower than this by itself.
const NAME_LEAST: f32 = 200.0;

/// Figures line up on their last digit.
fn right_aligned(c: Col) -> bool {
    matches!(c, Col::Size | Col::TimeLeft | Col::Rate)
}

/// The columns' widths in a list `room` wide: as they were dragged, or the name takes what the
/// others leave.
fn column_widths(kept: &[f32], room: f32) -> Vec<f32> {
    if kept.len() == COLS.len() {
        return kept.iter().map(|w| w.clamp(40.0, 900.0)).collect();
    }
    let mut w: Vec<f32> = COLS.iter().map(|c| c.2).collect();
    let others = |w: &[f32]| w[1..].iter().sum::<f32>();
    // Short of room, the others give some up first, the description most, down to what still
    // shows their figures whole.
    for (i, least) in [(6, 64.0), (2, 116.0), (4, 100.0), (3, 68.0), (1, 74.0)] {
        let short = NAME_LEAST + others(&w) - room;
        if short > 0.0 {
            w[i] = (w[i] - short).max(least);
        }
    }
    w[0] = (room - others(&w)).max(NAME_LEAST);
    w
}

pub struct MainState {
    pub selected: Vec<u64>,
    anchor: Option<u64>,
    /// The row the arrow keys are on.
    cursor: Option<u64>,
    pub filter: Filter,
    sort: (Col, bool),
    pub search: String,
    /// The search bar (Ctrl+F) is shown.
    pub search_open: bool,
    /// Where the list is scrolled to, and how much of it shows.
    scroll: egui::Vec2,
    view: f32,
    /// A row to bring into view (chosen with the arrow keys).
    reveal: Option<usize>,
    pub show_categories: bool,
    dragging_out: bool,
}

impl Default for MainState {
    fn default() -> Self {
        MainState {
            selected: Vec::new(),
            anchor: None,
            cursor: None,
            filter: Filter::All,
            sort: (Col::Date, false),
            search: String::new(),
            search_open: false,
            scroll: egui::Vec2::ZERO,
            view: 0.0,
            reveal: None,
            show_categories: true,
            dragging_out: false,
        }
    }
}

const ROW: f32 = 26.0;
const HEADER: f32 = 26.0;

fn shown_ids(app: &App) -> Vec<u64> {
    let st = &app.main;
    let q = st.search.to_lowercase();
    let mut items: Vec<&Item> = app
        .list
        .items
        .iter()
        .filter(|i| match st.filter {
            Filter::All => true,
            Filter::Type(c) => i.category() == c,
            Filter::Unfinished => i.status != Status::Complete,
            Filter::Finished => i.status == Status::Complete,
        })
        .filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q) || i.url.to_lowercase().contains(&q) || i.host().contains(&q))
        .collect();
    let (col, asc) = st.sort;
    items.sort_by(|a, b| {
        let o = match col {
            Col::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Col::Size => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            Col::Status => (a.status as u8, a.fraction().unwrap_or(0.0) as u64).cmp(&(b.status as u8, b.fraction().unwrap_or(0.0) as u64)),
            Col::TimeLeft | Col::Rate => a.id.cmp(&b.id),
            Col::Date => a.finished.max(a.added).cmp(&b.finished.max(b.added)).then(a.id.cmp(&b.id)),
            Col::Site => a.host().cmp(&b.host()),
        };
        if asc { o } else { o.reverse() }
    });
    items.iter().map(|i| i.id).collect()
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    keys(app, ctx);
    menu(app, ctx);
    toolbar(app, ctx);
    status_bar(app, ctx);
    search_bar(app, ctx);
    if app.main.show_categories {
        egui::SidePanel::left("categories")
            .resizable(true)
            .default_width(app.settings.sidebar_width)
            .width_range(130.0..=320.0)
            .frame(egui::Frame::NONE.fill(winui::pal().list).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
            .show(ctx, |ui| {
                categories(app, ui);
                app.settings.sidebar_width = ui.max_rect().width();
            });
    }
    if app.settings.show_preview {
        egui::SidePanel::right("preview")
            .resizable(true)
            .default_width(app.settings.preview_width)
            .width_range(200.0..=520.0)
            .frame(egui::Frame::NONE.fill(winui::pal().list).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
            .show(ctx, |ui| {
                let picked = selected_items(app);
                let speed = match picked.as_slice() {
                    [one] => app.jobs.get(&one.id).map(|j| j.snapshot().speed),
                    _ => None,
                };
                super::preview::show(ui, &picked, speed);
                app.settings.preview_width = ui.max_rect().width();
            });
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(winui::pal().list).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
        .show(ctx, |ui| table(app, ui));
}

fn selected_items(app: &App) -> Vec<Item> {
    app.main.selected.iter().filter_map(|id| app.list.get(*id).cloned()).collect()
}

fn keys(app: &mut App, ctx: &egui::Context) {
    if ctx.wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
        return;
    }
    use egui::{Key, Modifiers};
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if pressed(Modifiers::COMMAND, Key::N) {
        app.open_add_url();
    }
    if pressed(Modifiers::COMMAND, Key::B) {
        app.batch.get_or_insert_with(|| super::batch::Batch::new(&app.settings));
    }
    if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
        copy_files(app);
    }
    if pressed(Modifiers::COMMAND, Key::A) {
        app.main.selected = shown_ids(app);
    }
    // The arrows walk the list, with Shift they take the rows on the way too.
    let (step, shift) = ctx.input(|i| {
        let page = (app.main.view / ROW).floor().max(2.0) as i64 - 1;
        let step = [(Key::ArrowUp, -1), (Key::ArrowDown, 1), (Key::PageUp, -page), (Key::PageDown, page), (Key::Home, i64::MIN / 2), (Key::End, i64::MAX / 2)]
            .into_iter()
            .find(|(k, _)| i.key_pressed(*k))
            .map(|(_, n)| n);
        (step, i.modifiers.shift)
    });
    if let Some(step) = step {
        let ids = shown_ids(app);
        let at = |id: &u64| ids.iter().position(|x| x == id);
        if !ids.is_empty() {
            let last = ids.len() as i64 - 1;
            let to = match app.main.cursor.as_ref().and_then(at).filter(|_| !app.main.selected.is_empty()) {
                Some(c) => (c as i64 + step).clamp(0, last) as usize,
                None if step < 0 => last as usize,
                None => 0,
            };
            if shift {
                let a = app.main.anchor.as_ref().and_then(at).unwrap_or(to);
                app.main.selected = ids[a.min(to)..=a.max(to)].to_vec();
            } else {
                app.main.selected = vec![ids[to]];
                app.main.anchor = Some(ids[to]);
            }
            app.main.cursor = Some(ids[to]);
            app.main.reveal = Some(to);
        }
    }
    if pressed(Modifiers::NONE, Key::Delete) {
        ask_delete(app);
    }
    if pressed(Modifiers::NONE, Key::Enter) {
        open_selected(app);
    }
    if pressed(Modifiers::NONE, Key::F2) || pressed(Modifiers::ALT, Key::Enter) {
        if let Some(id) = app.main.selected.first() {
            app.properties = Some(super::properties::Properties::new(*id, &app.list));
        }
    }
    if pressed(Modifiers::ALT, Key::P) {
        app.settings.show_preview = !app.settings.show_preview;
        app.changed();
    }
    if pressed(Modifiers::COMMAND, Key::F) {
        app.main.search_open = true;
        ctx.memory_mut(|m| m.request_focus(egui::Id::new(("field", "search"))));
    }
}

/// Ctrl+F: a search bar over the list (the toolbar's corner has the Updates button).
fn search_bar(app: &mut App, ctx: &egui::Context) {
    if !app.main.search_open && app.main.search.is_empty() {
        return;
    }
    egui::TopBottomPanel::top("search")
        .exact_height(34.0)
        .frame(egui::Frame::NONE.fill(winui::BG()).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
        .show(ctx, |ui| {
            let o = ui.max_rect().min;
            let w = ui.max_rect().width();
            let p = ui.painter().clone();
            winui::text(&p, o.x + 10.0, o.y + 21.0, "Search", winui::TEXT());
            let rc = winui::r(o, 62.0, 5.0, (w - 160.0).clamp(120.0, 420.0), 24.0);
            let mut s = std::mem::take(&mut app.main.search);
            let resp = winui::text_field(ui, rc, &mut s, "search", true);
            if s.is_empty() && !resp.has_focus() {
                p.text(pos2(rc.min.x + 8.0, rc.center().y), Align2::LEFT_CENTER, "Name or address", winui::font(), winui::pal().placeholder);
            }
            let close = winui::button(ui, winui::r(o, rc.max.x - o.x + 8.0, 5.0, 70.0, 24.0), "Close", ButtonKind::Normal, false, None);
            let escape = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
            if close.clicked() || escape {
                s.clear();
                app.main.search_open = false;
            }
            app.main.search = s;
        });
}

fn ask_delete(app: &mut App) {
    let ids = app.main.selected.clone();
    if !ids.is_empty() {
        let any_done = ids.iter().any(|id| app.list.get(*id).is_some_and(|i| i.status == Status::Complete));
        app.asks.push(super::ask::Ask::delete(ids, any_done));
    }
}

fn open_selected(app: &mut App) {
    for it in selected_items(app) {
        if it.status == Status::Complete {
            #[cfg(windows)]
            crate::win::open(&it.path());
        } else if app.jobs.contains_key(&it.id) {
            app.progress.entry(it.id).or_insert_with(|| super::progress::ProgressWin::new(it.id, app.settings.show_details));
        }
    }
}

fn copy_files(app: &App) {
    let paths: Vec<_> = selected_items(app).iter().filter(|i| i.status == Status::Complete).map(|i| i.path()).collect();
    #[cfg(windows)]
    if !paths.is_empty() {
        crate::win::copy_files(&paths);
    }
}

fn menu(app: &mut App, ctx: &egui::Context) {
    egui::TopBottomPanel::top("menu")
        .frame(egui::Frame::NONE.fill(winui::pal().list).inner_margin(egui::Margin::symmetric(4, 2)))
        .show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                let sel = selected_items(app);
                let any = !sel.is_empty();
                let done: Vec<&Item> = sel.iter().filter(|i| i.status == Status::Complete).collect();
                ui.menu_button("Tasks", |ui| {
                    if ui.add(egui::Button::new("Add new download...").shortcut_text("Ctrl+N")).clicked() {
                        app.open_add_url();
                    }
                    if ui.add(egui::Button::new("Add batch download...").shortcut_text("Ctrl+B")).clicked() {
                        app.batch = Some(super::batch::Batch::new(&app.settings));
                    }
                    ui.separator();
                    if ui.button("Screen recorder...").clicked() {
                        app.screen_recorder.get_or_insert_with(crate::rec::screenwin::ScreenRecorder::new);
                    }
                    if ui.button("Audio recorder...").clicked() {
                        app.audio_recorder.get_or_insert_with(crate::rec::audiowin::AudioRecorder::new);
                    }
                    if ui.button("Media editor...").clicked() {
                        app.editor.get_or_insert_with(|| crate::rec::editorwin::MediaEditor::new(None));
                    }
                    ui.separator();
                    if ui.button("Exit").clicked() {
                        app.ask_quit(ui.ctx(), false);
                    }
                });
                ui.menu_button("File", |ui| {
                    file_menu(app, ui, &sel);
                });
                ui.menu_button("Downloads", |ui| {
                    if ui.add_enabled(any, egui::Button::new("Resume")).clicked() {
                        for i in &sel {
                            app.resume(i.id);
                        }
                    }
                    if ui.add_enabled(any, egui::Button::new("Stop")).clicked() {
                        for i in &sel {
                            app.stop(i.id);
                        }
                    }
                    if ui.button("Stop all").clicked() {
                        let ids: Vec<u64> = app.list.items.iter().filter(|i| i.is_active()).map(|i| i.id).collect();
                        for id in ids {
                            app.stop(id);
                        }
                    }
                    if ui.button("Resume all").clicked() {
                        let ids: Vec<u64> = app.list.items.iter().filter(|i| matches!(i.status, Status::Paused | Status::Failed)).map(|i| i.id).collect();
                        for id in ids {
                            app.resume(id);
                        }
                    }
                    ui.separator();
                    if ui.add_enabled(any, egui::Button::new("Delete...").shortcut_text("Del")).clicked() {
                        ask_delete(app);
                    }
                    if ui.button("Delete completed").clicked() {
                        let ids: Vec<u64> = app.list.items.iter().filter(|i| i.status == Status::Complete).map(|i| i.id).collect();
                        app.delete(&ids, false);
                    }
                    ui.separator();
                    if ui.button("Options...").clicked() {
                        app.options = Some(super::options::Options::new(&app.settings));
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut app.main.show_categories, "Categories");
                    if ui.add(egui::Button::selectable(app.settings.show_preview, "Preview pane").shortcut_text("Alt+P")).clicked() {
                        app.settings.show_preview = !app.settings.show_preview;
                        app.changed();
                        ui.close();
                    }
                    let _ = done;
                    ui.separator();
                    if ui.add(egui::Button::new("Find in the list").shortcut_text("Ctrl+F")).clicked() {
                        app.main.search_open = true;
                        ui.ctx().memory_mut(|m| m.request_focus(egui::Id::new(("field", "search"))));
                    }
                    if ui.button("Browser integration...").clicked() {
                        app.browser_help = Some(super::browser::BrowserHelp::default());
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Check for updates...").clicked() {
                        app.update.check(true);
                        app.about = true;
                    }
                    if ui.button("About Media Downloader").clicked() {
                        app.about = true;
                    }
                });
            });
        });
}

fn file_menu(app: &mut App, ui: &mut Ui, sel: &[Item]) {
    let first = sel.first();
    let done = first.is_some_and(|i| i.status == Status::Complete);
    if ui.add_enabled(done, egui::Button::new("Open").shortcut_text("Enter")).clicked() {
        open_selected(app);
        ui.close();
    }
    if ui.add_enabled(done, egui::Button::new("Open with...")).clicked() {
        #[cfg(windows)]
        crate::win::open_with(&first.unwrap().path());
        ui.close();
    }
    if ui.add_enabled(first.is_some(), egui::Button::new("Open folder")).clicked() {
        #[cfg(windows)]
        crate::win::show_in_folder(&first.unwrap().path());
        ui.close();
    }
    if ui.add_enabled(done, egui::Button::new("Copy file").shortcut_text("Ctrl+Shift+C")).on_hover_text("Paste it in a folder, Telegram, WhatsApp...").clicked() {
        copy_files(app);
        ui.close();
    }
    if ui.add_enabled(first.is_some(), egui::Button::new("Copy address")).clicked() {
        #[cfg(windows)]
        crate::win::set_clipboard_text(&first.unwrap().url);
        ui.close();
    }
    ui.separator();
    if ui.add_enabled(first.is_some(), egui::Button::new("Properties / Rename...").shortcut_text("F2")).clicked() {
        app.properties = Some(super::properties::Properties::new(first.unwrap().id, &app.list));
        ui.close();
    }
}

fn toolbar(app: &mut App, ctx: &egui::Context) {
    egui::TopBottomPanel::top("toolbar")
        .exact_height(66.0)
        .frame(egui::Frame::NONE.fill(winui::pal().sidebar).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
        .show(ctx, |ui| {
            let sel = selected_items(app);
            let can_resume = sel.iter().any(|i| matches!(i.status, Status::Paused | Status::Failed));
            let can_stop = sel.iter().any(|i| i.is_active());
            let any_active = app.list.items.iter().any(|i| i.is_active());
            let mut x = ui.max_rect().min.x + 6.0;
            let y = ui.max_rect().min.y + 3.0;
            let mut btn = |ui: &mut Ui, icon: Icon, label: &str, enabled: bool, tip: &str| -> bool {
                let w = (winui::text_width(ui.painter(), label) + 18.0).max(62.0);
                let rc = Rect::from_min_size(pos2(x, y), vec2(w, 60.0));
                x += w + 2.0;
                let resp = ui.interact(rc, ui.id().with(("tb", label)), if enabled { Sense::click() } else { Sense::hover() });
                let ink = if enabled { winui::TEXT() } else { winui::pal().disabled };
                tool(ui, &resp, rc, icon, label, enabled, None, ink);
                let resp = resp.on_hover_text(tip);
                enabled && resp.clicked()
            };
            if btn(ui, Icon::AddUrl, "Add URL", true, "Add a new download (Ctrl+N)") {
                app.open_add_url();
            }
            if btn(ui, Icon::Resume, "Resume", can_resume, "Resume the selected downloads") {
                for i in &sel {
                    app.resume(i.id);
                }
            }
            if btn(ui, Icon::Stop, "Stop", can_stop, "Stop the selected downloads") {
                for i in &sel {
                    app.stop(i.id);
                }
            }
            if btn(ui, Icon::StopAll, "Stop All", any_active, "Stop every download") {
                let ids: Vec<u64> = app.list.items.iter().filter(|i| i.is_active()).map(|i| i.id).collect();
                for id in ids {
                    app.stop(id);
                }
            }
            if btn(ui, Icon::Delete, "Delete", !sel.is_empty(), "Delete the selected downloads (Del)") {
                ask_delete(app);
            }
            if btn(ui, Icon::DeleteCompleted, "Clear done", app.list.items.iter().any(|i| i.status == Status::Complete), "Remove finished downloads from the list (the files stay)") {
                let ids: Vec<u64> = app.list.items.iter().filter(|i| i.status == Status::Complete).map(|i| i.id).collect();
                app.delete(&ids, false);
            }
            if btn(ui, Icon::Options, "Options", true, "Options") {
                app.options = Some(super::options::Options::new(&app.settings));
            }
            if btn(ui, Icon::Batch, "Batch", true, "Download many links at once (Ctrl+B)") {
                app.batch = Some(super::batch::Batch::new(&app.settings));
            }
            if btn(ui, Icon::ScreenRecorder, "Record", true, "Screen recorder") {
                app.screen_recorder.get_or_insert_with(crate::rec::screenwin::ScreenRecorder::new);
            }
            if btn(ui, Icon::AudioRecorder, "Audio", true, "Audio recorder") {
                app.audio_recorder.get_or_insert_with(crate::rec::audiowin::AudioRecorder::new);
            }
            if btn(ui, Icon::MediaEditor, "Editor", true, "Media editor: cut, crop, convert") {
                app.editor.get_or_insert_with(|| crate::rec::editorwin::MediaEditor::new(None));
            }
            if btn(ui, Icon::Browser, "Browsers", true, "Add the Download button to your browser") {
                app.browser_help = Some(super::browser::BrowserHelp::default());
            }
            // Updates, on the right (version 6's button): it checks by itself, turns to the
            // accent colour when a new version is out, and opens the update window.
            let state = app.update.get();
            let (label, tip, ready) = match &state {
                crate::update::State::Available { version, .. } => (format!("Update to {version}"), format!("Media Downloader {version} is out: click to download and install it"), true),
                crate::update::State::Checking => ("Checking...".to_string(), "Looking for a new version".to_string(), false),
                crate::update::State::Downloading(_) => ("Downloading...".to_string(), "The update is downloading".to_string(), false),
                crate::update::State::Installing => ("Installing...".to_string(), "The app restarts in a moment".to_string(), false),
                crate::update::State::UpToDate => ("Updates".to_string(), format!("Media Downloader {} is the newest version", crate::VERSION), false),
                crate::update::State::Failed(e) => ("Updates".to_string(), format!("The last check failed: {e}"), false),
                crate::update::State::Idle => ("Updates".to_string(), "Check for a new version".to_string(), false),
            };
            let right = ui.max_rect().max.x - 6.0;
            let w = (winui::text_width(ui.painter(), &label) + 22.0).max(72.0);
            if right - w > x + 4.0 {
                let rc = Rect::from_min_size(pos2(right - w, y), vec2(w, 60.0));
                let resp = ui.interact(rc, ui.id().with("tb-updates"), Sense::click());
                let pal = winui::pal();
                let face = ready.then_some(pal.accent);
                tool(ui, &resp, rc, Icon::Update, &label, true, face, if ready { pal.on_accent } else { winui::TEXT() });
                if resp.on_hover_text(tip).clicked() {
                    if !ready && !matches!(state, crate::update::State::Checking | crate::update::State::Downloading(_) | crate::update::State::Installing) {
                        app.update.check(true);
                    }
                    app.about = true;
                }
            }
        });
}

/// One of the toolbar's big buttons, at `rc`: `face` is its own colour (Update, when there is one).
#[allow(clippy::too_many_arguments)]
fn tool(ui: &mut Ui, resp: &egui::Response, rc: Rect, icon: Icon, label: &str, enabled: bool, face: Option<Color32>, ink: Color32) {
    let pal = winui::pal();
    let down = enabled && resp.is_pointer_button_down_on();
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let size = motion::press(ui.ctx(), resp.id, down);
    let fill = match face {
        Some(_) if down => pal.accent_down,
        Some(f) => motion::mix(f, pal.accent_hot, hot),
        None if down => pal.hover_strong,
        None => pal.hover.gamma_multiply(hot),
    };
    motion::scaled(ui, rc.center(), size, |ui| {
        ui.painter().rect_filled(rc, winui::PANEL, fill);
        let at = Rect::from_center_size(pos2(rc.center().x, rc.min.y + 21.0), vec2(28.0, 28.0));
        match face {
            // On the accent colour the icon's own gradient doesn't read.
            Some(_) => icon.plain(crate::ui::theme::target().on_accent).paint_at(ui, at),
            None => icon.image(enabled).paint_at(ui, at),
        }
        ui.painter().text(pos2(rc.center().x, rc.max.y - 8.0), Align2::CENTER_BOTTOM, label, winui::font(), ink);
    });
    winui::focus_ring(ui, resp, rc.shrink(2.0), winui::PANEL);
}

fn status_bar(app: &mut App, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("status")
        .exact_height(24.0)
        .frame(egui::Frame::NONE.fill(winui::BG()).inner_margin(egui::Margin::symmetric(8, 3)))
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let total = app.list.items.len();
                let running = app.jobs.len();
                let waiting = app.list.items.iter().filter(|i| i.status == Status::Queued).count();
                let speed: f64 = app.jobs.values().map(|j| j.snapshot().speed).sum();
                let mut s = util::count(total, "download");
                if running > 0 {
                    s.push_str(&format!("   ·   Downloading: {running}"));
                }
                if waiting > 0 {
                    s.push_str(&format!("   ·   Waiting: {waiting}"));
                }
                if speed > 0.0 {
                    s.push_str(&format!("   ·   {}", util::rate(speed)));
                }
                ui.label(s);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ext = app.server.as_ref().map(|s| s.seen.load(std::sync::atomic::Ordering::SeqCst)).unwrap_or(0);
                    let on = ext > 0 && util::now() - ext < 600;
                    let (dot, text) = if app.server.is_none() {
                        (winui::ERROR(), "Browser connection off")
                    } else if on {
                        (winui::SUCCESS(), "Browser connected")
                    } else {
                        (winui::pal().placeholder, "Browser: waiting for the extension")
                    };
                    let r = ui.label(text).on_hover_text("Click Browsers on the toolbar to add the Download button to your browser");
                    let c = pos2(r.rect.min.x - 8.0, r.rect.center().y);
                    ui.painter().circle_filled(c, 4.0, dot);
                });
            });
        });
}

fn categories(app: &mut App, ui: &mut Ui) {
    ui.add_space(6.0);
    let counts = |f: Filter| -> usize {
        app.list
            .items
            .iter()
            .filter(|i| match f {
                Filter::All => true,
                Filter::Type(c) => i.category() == c,
                Filter::Unfinished => i.status != Status::Complete,
                Filter::Finished => i.status == Status::Complete,
            })
            .count()
    };
    let mut rows: Vec<(Filter, Icon, String, f32)> = vec![(Filter::All, Icon::All, "All Downloads".into(), 0.0)];
    for c in Category::ALL {
        rows.push((Filter::Type(c), Icon::of_category(c), c.name().to_string(), 16.0));
    }
    rows.push((Filter::Unfinished, Icon::Unfinished, "Unfinished".into(), 0.0));
    rows.push((Filter::Finished, Icon::Finished, "Finished".into(), 0.0));
    // No gaps between the rows: the pointer is always on one.
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    for (f, icon, name, indent) in rows {
        let n = counts(f);
        let (rc, resp) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
        let on = app.main.filter == f;
        let p = ui.painter();
        if on {
            p.rect_filled(rc.shrink2(vec2(4.0, 1.0)), winui::CONTROL, winui::pal().select);
        } else if resp.hovered() {
            p.rect_filled(rc.shrink2(vec2(4.0, 1.0)), winui::CONTROL, winui::pal().hover);
        }
        icon.image(true).paint_at(ui, Rect::from_min_size(pos2(rc.min.x + 10.0 + indent, rc.center().y - 8.0), vec2(16.0, 16.0)));
        winui::focus_ring(ui, &resp, rc.shrink2(vec2(6.0, 3.0)), winui::CONTROL);
        let p = ui.painter();
        let mut right = rc.max.x - 14.0;
        if n > 0 {
            right = p.text(pos2(right, rc.center().y), Align2::RIGHT_CENTER, util::integer(n as u64), winui::font(), winui::MUTED()).min.x - 6.0;
        }
        let x = rc.min.x + 34.0 + indent;
        p.text(pos2(x, rc.center().y), Align2::LEFT_CENTER, winui::shorten(p, &name, right - x), winui::font(), winui::TEXT());
        if resp.clicked() {
            app.main.filter = f;
        }
    }
}

/// The figures a row shows for its download.
struct RowFigures {
    status: String,
    fraction: Option<f64>,
    time_left: String,
    rate: String,
}

fn figures(app: &mut App, item: &Item, now: f64) -> (RowFigures, bool) {
    let live = app.jobs.get(&item.id).map(|j| j.snapshot());
    let mut busy = false;
    let f = match item.status {
        Status::Complete => RowFigures { status: "Complete".into(), fraction: None, time_left: String::new(), rate: String::new() },
        Status::Failed => RowFigures { status: format!("Error: {}", item.error), fraction: None, time_left: String::new(), rate: String::new() },
        Status::Paused => RowFigures {
            status: match item.fraction() {
                Some(f) if f > 0.0 => format!("Stopped  {:.1}%", f * 100.0),
                _ => "Stopped".into(),
            },
            fraction: item.fraction(),
            time_left: String::new(),
            rate: String::new(),
        },
        Status::Queued => RowFigures { status: "Waiting".into(), fraction: item.fraction(), time_left: String::new(), rate: String::new() },
        Status::Downloading => {
            let l = live.unwrap_or_default();
            // The list's own glide (the progress window has its parts in another).
            let g = app.glides.entry(item.id | 1 << 63).or_default();
            let parts: Vec<(u64, u64)> = Vec::new();
            let d = g.step(now, l.downloaded, &parts, false);
            busy = d.busy;
            let total = l.total.filter(|t| *t > 0);
            // Joining (after the download): the bar shows how far that has got.
            let fraction = match l.join {
                Some(j) => Some(j as f64),
                None => total.map(|t| (d.done / t as f64).clamp(0.0, 1.0)),
            };
            let left = match (total, l.speed > 1.0) {
                (Some(t), true) => util::duration(t.saturating_sub(l.downloaded) as f64 / l.speed),
                _ => String::new(),
            };
            let status = match fraction {
                Some(fr) if l.stage.starts_with("Receiving") => format!("{:.1}%", fr * 100.0),
                _ => l.stage.clone(),
            };
            RowFigures { status, fraction: fraction.or(Some(-1.0)), time_left: left, rate: util::rate(l.speed) }
        }
    };
    (f, busy)
}

fn table(app: &mut App, ui: &mut Ui) {
    let ids = shown_ids(app);
    let full = ui.max_rect();
    let now = ui.input(|i| i.time);
    let widths = column_widths(&app.settings.column_widths, full.width());
    // Rows.
    let body = Rect::from_min_max(pos2(full.min.x, full.min.y + HEADER), full.max);
    // A click on the empty area clears the selection (under the rows, which take their own clicks).
    let empty = ui.interact(body, ui.id().with("empty"), Sense::CLICK);
    if empty.clicked() && !ui.input(|i| i.modifiers.command) {
        app.main.selected.clear();
    }
    let mut any_busy = false;
    let mut context_target: Option<u64> = None;
    if ids.is_empty() {
        nothing(app, ui, body);
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        // No gaps between the rows: a click between two used to clear the selection.
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::both().auto_shrink([false, false]);
        if let Some(row) = app.main.reveal.take() {
            let top = row as f32 * ROW;
            let (from, view) = (app.main.scroll.y, app.main.view);
            if top < from {
                area = area.vertical_scroll_offset(top);
            } else if top + ROW > from + view {
                area = area.vertical_scroll_offset(top + ROW - view);
            }
        }
        let out = area.show_rows(ui, ROW, ids.len(), |ui, range| {
            let total_w: f32 = widths.iter().sum::<f32>().max(ui.available_width());
            for row in range {
                let Some(id) = ids.get(row).copied() else { continue };
                let Some(item) = app.list.get(id).cloned() else { continue };
                let (rc, resp) = ui.allocate_exact_size(vec2(total_w, ROW), Sense::CLICK | Sense::DRAG);
                let selected = app.main.selected.contains(&id);
                let p = ui.painter().clone();
                if selected {
                    p.rect_filled(rc, CornerRadius::ZERO, winui::pal().select);
                } else if resp.hovered() {
                    p.rect_filled(rc, CornerRadius::ZERO, winui::pal().hover);
                } else if row % 2 == 1 {
                    p.rect_filled(rc, CornerRadius::ZERO, winui::pal().list_alt);
                }
                let (fig, busy) = figures(app, &item, now);
                any_busy |= busy;
                let mut cx = rc.min.x;
                for (i, (col, _, _)) in COLS.iter().enumerate() {
                    let w = widths[i];
                    let cell = Rect::from_min_size(pos2(cx, rc.min.y), vec2(w, ROW));
                    let clip = p.with_clip_rect(cell.shrink2(vec2(2.0, 0.0)).intersect(body));
                    let text = |s: &str, color: Color32| {
                        let shown = winui::shorten(&clip, s, w - 16.0);
                        let (at, side) = if right_aligned(*col) { (cell.max.x - 10.0, Align2::RIGHT_CENTER) } else { (cell.min.x + 8.0, Align2::LEFT_CENTER) };
                        clip.text(pos2(at, cell.center().y), side, shown, winui::font(), color);
                    };
                    match col {
                        Col::Name => {
                            Icon::of_category(item.category()).image(true).paint_at(ui, Rect::from_min_size(pos2(cell.min.x + 6.0, cell.center().y - 8.0), vec2(16.0, 16.0)));
                            let shown = winui::shorten(&clip, &item.name, w - 34.0);
                            clip.text(pos2(cell.min.x + 28.0, cell.center().y), Align2::LEFT_CENTER, shown, winui::font(), winui::TEXT());
                        }
                        Col::Size => text(&item.size.map(util::size).unwrap_or_default(), winui::TEXT()),
                        Col::Status => {
                            if item.status == Status::Downloading || (item.status == Status::Paused && fig.fraction.is_some_and(|f| f > 0.0)) {
                                let bar = Rect::from_min_size(pos2(cell.min.x + 6.0, cell.center().y - 8.0), vec2(w - 12.0, 16.0));
                                let frac = fig.fraction.filter(|f| *f >= 0.0).map(|f| f as f32);
                                let fill = if item.status == Status::Downloading { winui::pal().bar_bottom } else { winui::pal().warn };
                                match frac {
                                    Some(f) => winui::bar(&clip, bar, 0.0, f, fill),
                                    None => winui::progress_bar(&clip, bar, None, now),
                                }
                                let shown = winui::shorten(&clip, &fig.status, w - 20.0);
                                // Size not known: its bar runs under the text, which keeps its ink.
                                winui::bar_text(&clip, bar, frac.unwrap_or(0.0), fill, &shown);
                            } else {
                                let c = match item.status {
                                    Status::Complete => winui::SUCCESS(),
                                    Status::Failed => winui::ERROR(),
                                    _ => winui::TEXT(),
                                };
                                text(&fig.status, c);
                            }
                        }
                        Col::TimeLeft => text(&fig.time_left, winui::TEXT()),
                        Col::Rate => text(&fig.rate, winui::TEXT()),
                        Col::Date => text(&util::date(if item.finished > 0 { item.finished } else { item.added }), winui::TEXT()),
                        Col::Site => {
                            let d = match item.kind {
                                Kind::Video if item.mode == "Audio" => format!("{} · audio", item.host()),
                                Kind::Video | Kind::Hls | Kind::Pair => format!("{} · video", item.host()),
                                Kind::File => item.host(),
                            };
                            text(&d, winui::MUTED())
                        }
                    }
                    cx += w;
                }
                // Selection, as Explorer's.
                if resp.clicked() || (resp.secondary_clicked() && !selected) {
                    app.main.cursor = Some(id);
                    let m = ui.input(|i| i.modifiers);
                    if m.command {
                        if selected {
                            app.main.selected.retain(|s| *s != id);
                        } else {
                            app.main.selected.push(id);
                        }
                        app.main.anchor = Some(id);
                    } else if m.shift {
                        let a = app.main.anchor.and_then(|a| ids.iter().position(|x| *x == a)).unwrap_or(row);
                        let (lo, hi) = (a.min(row), a.max(row));
                        app.main.selected = ids[lo..=hi].to_vec();
                    } else {
                        app.main.selected = vec![id];
                        app.main.anchor = Some(id);
                    }
                }
                if resp.double_clicked() {
                    app.main.selected = vec![id];
                    open_selected(app);
                }
                // Drag finished files out into a folder, Telegram, WhatsApp, a browser...
                if resp.drag_started() && item.status == Status::Complete && !app.main.dragging_out {
                    if !app.main.selected.contains(&id) {
                        app.main.selected = vec![id];
                    }
                    app.main.dragging_out = true;
                    let paths: Vec<_> = selected_items(app).iter().filter(|i| i.status == Status::Complete).map(|i| i.path()).collect();
                    #[cfg(windows)]
                    crate::win::drag_files(&paths);
                }
                if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                    app.main.dragging_out = false;
                }
                if resp.secondary_clicked() || resp.context_menu_opened() {
                    context_target = Some(id);
                }
                resp.context_menu(|ui| row_menu(app, ui));
            }
        });
        app.main.scroll = out.state.offset;
        app.main.view = out.inner_rect.height();
    });
    header(app, ui, Rect::from_min_size(full.min, vec2(full.width(), HEADER)), &widths);
    let _ = context_target;
    if any_busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
    }
}

/// The columns' names, over the rows (and scrolled sideways with them): a click sorts, a drag
/// on an edge resizes, a double click on an edge gives the columns their own widths back.
fn header(app: &mut App, ui: &mut Ui, at: Rect, widths: &[f32]) {
    let p = ui.painter().with_clip_rect(at);
    let pal = winui::pal();
    p.rect_filled(at, CornerRadius::ZERO, pal.header_bottom);
    p.line_segment([at.left_bottom(), at.right_bottom()], Stroke::new(1.0_f32, pal.border_soft));
    let mut x = at.min.x - app.main.scroll.x;
    for (i, (col, name, _)) in COLS.iter().enumerate() {
        let w = widths[i];
        let rc = Rect::from_min_size(pos2(x, at.min.y), vec2(w, HEADER));
        x += w;
        let seen = rc.intersect(at);
        if !seen.is_positive() {
            continue;
        }
        let resp = ui.interact(seen, ui.id().with(("hdr", i)), Sense::click());
        let sorted = app.main.sort.0 == *col;
        if resp.hovered() {
            p.rect_filled(rc.shrink2(vec2(1.0, 2.0)), winui::CONTROL, if resp.is_pointer_button_down_on() { pal.hover_strong } else { pal.hover });
        }
        winui::focus_ring(ui, &resp, seen.shrink2(vec2(2.0, 3.0)), winui::CONTROL);
        if resp.clicked() {
            app.main.sort = if sorted { (*col, !app.main.sort.1) } else { (*col, true) };
        }
        let ink = if sorted { pal.text } else { pal.muted };
        let room = w - 16.0 - if sorted { 14.0 } else { 0.0 };
        let shown = winui::shorten(&p, name, room);
        let mark = if right_aligned(*col) {
            let t = p.text(pos2(rc.max.x - 10.0, rc.center().y), Align2::RIGHT_CENTER, shown, winui::font(), ink);
            t.min.x - 9.0
        } else {
            let t = p.text(pos2(rc.min.x + 8.0, rc.center().y), Align2::LEFT_CENTER, shown, winui::font(), ink);
            t.max.x + 9.0
        };
        if sorted {
            // The arrow beside the name points the way the list runs.
            let (y, d) = (rc.center().y, if app.main.sort.1 { -1.75 } else { 1.75 });
            p.add(egui::Shape::line(vec![pos2(mark - 3.5, y - d), pos2(mark, y + d), pos2(mark + 3.5, y - d)], Stroke::new(1.4_f32, pal.arrow)));
        }
        p.line_segment([pos2(rc.max.x - 1.0, rc.min.y + 7.0), pos2(rc.max.x - 1.0, rc.max.y - 7.0)], Stroke::new(1.0_f32, pal.border_soft));
        let grip = Rect::from_min_max(pos2(rc.max.x - 4.0, rc.min.y), pos2(rc.max.x + 3.0, rc.max.y)).intersect(at);
        let g = ui.interact(grip, ui.id().with(("grip", i)), Sense::CLICK | Sense::DRAG);
        if g.hovered() || g.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if g.dragged() {
            let mut kept = widths.to_vec();
            // The edge stays under the pointer.
            if let Some(to) = g.interact_pointer_pos() {
                kept[i] = (to.x - rc.min.x).clamp(40.0, 900.0);
            }
            app.settings.column_widths = kept;
        }
        if g.drag_stopped() {
            app.changed();
        }
        if g.double_clicked() {
            app.settings.column_widths.clear();
            app.changed();
        }
    }
}

/// An empty list says why it is empty, and the way on.
fn nothing(app: &mut App, ui: &mut Ui, rc: Rect) {
    let q = app.main.search.trim().to_string();
    let (icon, title, line, go) = if !q.is_empty() {
        (Icon::All, format!("No matches for \"{}\"", q.chars().take(40).collect::<String>()), "Try another name or address.", "Clear search")
    } else if app.list.items.is_empty() {
        (Icon::AddUrl, "No downloads yet".to_string(), "Paste a link, or use the Download button on a video in your browser.", "Add URL")
    } else {
        let (icon, what) = match app.main.filter {
            Filter::Type(Category::Other) => (Icon::General, "other files".to_string()),
            Filter::Type(c) => (Icon::of_category(c), format!("{} downloads", c.name().to_lowercase())),
            Filter::Unfinished => (Icon::Finished, "unfinished downloads".to_string()),
            _ => (Icon::Unfinished, "finished downloads".to_string()),
        };
        (icon, format!("No {what}"), "Every other download is under All Downloads.", "Show all")
    };
    let c = pos2(rc.center().x, rc.min.y + (rc.height() * 0.36).max(70.0));
    icon.image(true).paint_at(ui, Rect::from_center_size(c - vec2(0.0, 38.0), vec2(40.0, 40.0)));
    let p = ui.painter().with_clip_rect(rc);
    p.text(c, Align2::CENTER_CENTER, winui::shorten(&p, &title, rc.width() - 24.0), egui::FontId::new(14.0, egui::FontFamily::Name("bold".into())), winui::TEXT());
    p.text(c + vec2(0.0, 22.0), Align2::CENTER_CENTER, winui::shorten(&p, line, rc.width() - 24.0), winui::font(), winui::MUTED());
    if winui::button(ui, Rect::from_center_size(c + vec2(0.0, 56.0), vec2(120.0, 28.0)), go, ButtonKind::Normal, false, None).clicked() {
        match go {
            "Clear search" => app.main.search.clear(),
            "Add URL" => app.open_add_url(),
            _ => app.main.filter = Filter::All,
        }
    }
}

fn row_menu(app: &mut App, ui: &mut Ui) {
    let sel = selected_items(app);
    let Some(first) = sel.first().cloned() else { return };
    let done = first.status == Status::Complete;
    if done {
        if ui.button("Open").clicked() {
            open_selected(app);
            ui.close();
        }
        if ui.button("Open with...").clicked() {
            #[cfg(windows)]
            crate::win::open_with(&first.path());
            ui.close();
        }
    }
    if ui.button("Open folder").clicked() {
        #[cfg(windows)]
        crate::win::show_in_folder(&first.path());
        ui.close();
    }
    if done && ui.button("Copy file    Ctrl+Shift+C").clicked() {
        copy_files(app);
        ui.close();
    }
    if !done && first.kind == Kind::File && first.size.is_some() && ui.button("Show progress window").clicked() {
        app.progress.entry(first.id).or_insert_with(|| super::progress::ProgressWin::new(first.id, app.settings.show_details));
        ui.close();
    }
    ui.separator();
    if sel.iter().any(|i| matches!(i.status, Status::Paused | Status::Failed)) && ui.button("Resume").clicked() {
        for i in &sel {
            app.resume(i.id);
        }
        ui.close();
    }
    if sel.iter().any(|i| i.is_active()) && ui.button("Stop").clicked() {
        for i in &sel {
            app.stop(i.id);
        }
        ui.close();
    }
    if ui.button("Download again").clicked() {
        for i in &sel {
            app.redownload(i.id);
        }
        ui.close();
    }
    if ui.button("Copy address").clicked() {
        #[cfg(windows)]
        crate::win::set_clipboard_text(&first.url);
        ui.close();
    }
    ui.separator();
    if ui.button("Delete...").clicked() {
        ask_delete(app);
        ui.close();
    }
    if ui.button("Properties / Rename...").clicked() {
        app.properties = Some(super::properties::Properties::new(first.id, &app.list));
        ui.close();
    }
}

pub fn unused(_: Pos2) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_takes_the_room_the_other_columns_leave() {
        let w = column_widths(&[], 1200.0);
        assert!((w.iter().sum::<f32>() - 1200.0).abs() < 0.01);
        // The window as it opens, with the preview: everything fits, nothing to scroll.
        let w = column_widths(&[], 747.0);
        assert!((w.iter().sum::<f32>() - 747.0).abs() < 0.01 && w[0] >= NAME_LEAST, "{w:?}");
        // A narrow list: the name stays readable and the rest is a scroll away.
        assert_eq!(column_widths(&[], 500.0)[0], NAME_LEAST);
        // Widths someone dragged are kept; a list from another version isn't.
        let mine = vec![100.0, 10.0, 60.0, 70.0, 80.0, 90.0, 5000.0];
        assert_eq!(column_widths(&mine, 1200.0), vec![100.0, 40.0, 60.0, 70.0, 80.0, 90.0, 900.0]);
        assert_eq!(column_widths(&mine[..3], 1200.0), column_widths(&[], 1200.0));
    }
}
