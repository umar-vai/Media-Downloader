//! The main window, as IDM's: the menu, the toolbar of big buttons, the categories on the left,
//! the download list with its gliding progress bars, and the status bar.

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::app::App;
use crate::icons::Icon;
use crate::model::{Item, Kind, Status};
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

const COLS: [(Col, &str, f32); 7] = [
    (Col::Name, "File Name", 300.0),
    (Col::Size, "Size", 82.0),
    (Col::Status, "Status", 160.0),
    (Col::TimeLeft, "Time left", 82.0),
    (Col::Rate, "Transfer rate", 96.0),
    (Col::Date, "Last Try Date", 118.0),
    (Col::Site, "Description", 160.0),
];

pub struct MainState {
    pub selected: Vec<u64>,
    anchor: Option<u64>,
    pub filter: Filter,
    sort: (Col, bool),
    pub search: String,
    /// The search bar (Ctrl+F) is shown.
    pub search_open: bool,
    widths: Vec<f32>,
    pub show_categories: bool,
    dragging_out: bool,
}

impl Default for MainState {
    fn default() -> Self {
        MainState {
            selected: Vec::new(),
            anchor: None,
            filter: Filter::All,
            sort: (Col::Date, false),
            search: String::new(),
            search_open: false,
            widths: COLS.iter().map(|c| c.2).collect(),
            show_categories: true,
            dragging_out: false,
        }
    }
}

const ROW: f32 = 22.0;
const HEADER: f32 = 24.0;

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
    if ctx.wants_keyboard_input() {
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
        .exact_height(32.0)
        .frame(egui::Frame::NONE.fill(winui::BG()).stroke(Stroke::new(1.0_f32, winui::pal().border_soft)))
        .show(ctx, |ui| {
            let o = ui.max_rect().min;
            let w = ui.max_rect().width();
            let p = ui.painter().clone();
            winui::text(&p, o.x + 10.0, o.y + 20.0, "Search", winui::TEXT());
            let rc = winui::r(o, 62.0, 4.0, (w - 160.0).clamp(120.0, 420.0), 24.0);
            let mut s = std::mem::take(&mut app.main.search);
            let resp = winui::text_field(ui, rc, &mut s, "search", true);
            if s.is_empty() && !resp.has_focus() {
                p.text(pos2(rc.min.x + 6.0, rc.center().y), Align2::LEFT_CENTER, "Name or address (Ctrl+F)", winui::font(), winui::pal().placeholder);
            }
            let close = winui::button(ui, winui::r(o, rc.max.x - o.x + 8.0, 4.0, 70.0, 24.0), "Close", ButtonKind::Normal, false, None);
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
                let p = ui.painter();
                if enabled && resp.hovered() {
                    let fill = if resp.is_pointer_button_down_on() { winui::pal().hover_strong } else { winui::pal().hover };
                    p.rect_filled(rc, CornerRadius::same(4), fill);
                    p.rect_stroke(rc, CornerRadius::same(4), Stroke::new(1.0_f32, winui::pal().hover_strong), StrokeKind::Inside);
                }
                let img = Rect::from_center_size(pos2(rc.center().x, rc.min.y + 20.0), vec2(30.0, 30.0));
                icon.image(enabled).paint_at(ui, img);
                let ink = if enabled { winui::TEXT() } else { winui::pal().disabled };
                ui.painter().text(pos2(rc.center().x, rc.max.y - 8.0), Align2::CENTER_BOTTOM, label, winui::font(), ink);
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
            if btn(ui, Icon::DeleteCompleted, "Delete Co...", app.list.items.iter().any(|i| i.status == Status::Complete), "Remove finished downloads from the list (the files stay)") {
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
                let p = ui.painter();
                let pal = winui::pal();
                if ready {
                    let face = if resp.is_pointer_button_down_on() { pal.accent_down } else if resp.hovered() { pal.accent_hot } else { pal.accent };
                    p.rect_filled(rc, CornerRadius::same(4), face);
                } else if resp.hovered() {
                    let fill = if resp.is_pointer_button_down_on() { pal.hover_strong } else { pal.hover };
                    p.rect_filled(rc, CornerRadius::same(4), fill);
                    p.rect_stroke(rc, CornerRadius::same(4), Stroke::new(1.0_f32, pal.hover_strong), StrokeKind::Inside);
                }
                let img = Rect::from_center_size(pos2(rc.center().x, rc.min.y + 20.0), vec2(30.0, 30.0));
                Icon::Update.image(true).paint_at(ui, img);
                if ready {
                    // A dot on the icon, as an unread badge.
                    let t = ui.input(|i| i.time);
                    let r = 4.0 + 1.0 * ((t * 3.0).sin() as f32 + 1.0) / 2.0;
                    p.circle_filled(img.right_top() + vec2(-2.0, 3.0), r, pal.error);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
                }
                let ink = if ready { pal.on_accent } else { winui::TEXT() };
                p.text(pos2(rc.center().x, rc.max.y - 8.0), Align2::CENTER_BOTTOM, &label, winui::font(), ink);
                if resp.on_hover_text(tip).clicked() {
                    if !ready && !matches!(state, crate::update::State::Checking | crate::update::State::Downloading(_) | crate::update::State::Installing) {
                        app.update.check(true);
                    }
                    app.about = true;
                }
            }
        });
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
                let mut s = format!("{total} downloads");
                if running > 0 {
                    s.push_str(&format!("   |   Downloading: {running}"));
                }
                if waiting > 0 {
                    s.push_str(&format!("   |   Waiting: {waiting}"));
                }
                if speed > 0.0 {
                    s.push_str(&format!("   |   {}", util::rate(speed)));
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
    let width = ui.available_width();
    for (f, icon, name, indent) in rows {
        let n = counts(f);
        let (rc, resp) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
        let on = app.main.filter == f;
        let p = ui.painter();
        if on {
            p.rect_filled(rc.shrink2(vec2(4.0, 1.0)), CornerRadius::same(4), winui::pal().select);
        } else if resp.hovered() {
            p.rect_filled(rc.shrink2(vec2(4.0, 1.0)), CornerRadius::same(4), winui::pal().hover);
        }
        icon.image(true).paint_at(ui, Rect::from_min_size(pos2(rc.min.x + 10.0 + indent, rc.center().y - 8.0), vec2(16.0, 16.0)));
        let label = if n > 0 { format!("{name} ({n})") } else { name };
        ui.painter().text(pos2(rc.min.x + 32.0 + indent, rc.center().y), Align2::LEFT_CENTER, label, winui::font(), winui::TEXT());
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
    // Header.
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
    {
        let p = ui.painter();
        winui::gradient_rect(p, header, winui::pal().header_top, winui::pal().header_bottom);
        p.line_segment([header.left_bottom(), header.right_bottom()], Stroke::new(1.0_f32, winui::pal().border_soft));
    }
    let mut x = full.min.x;
    let mut col_x = Vec::new();
    for (i, (col, name, _)) in COLS.iter().enumerate() {
        let w = app.main.widths[i];
        col_x.push(x);
        let rc = Rect::from_min_size(pos2(x, full.min.y), vec2(w, HEADER));
        let resp = ui.interact(rc, ui.id().with(("hdr", i)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rc, CornerRadius::ZERO, winui::pal().hover);
        }
        if resp.clicked() {
            app.main.sort = if app.main.sort.0 == *col { (*col, !app.main.sort.1) } else { (*col, true) };
        }
        let p = ui.painter();
        p.text(pos2(x + 8.0, rc.center().y), Align2::LEFT_CENTER, name, winui::font(), winui::TEXT());
        if app.main.sort.0 == *col {
            let ax = rc.center().x;
            let (tip, base) = if app.main.sort.1 { (rc.min.y + 3.0, rc.min.y + 7.0) } else { (rc.min.y + 7.0, rc.min.y + 3.0) };
            let st = Stroke::new(1.0_f32, winui::pal().check_edge);
            p.line_segment([pos2(ax - 4.0, base), pos2(ax, tip)], st);
            p.line_segment([pos2(ax, tip), pos2(ax + 4.0, base)], st);
        }
        p.line_segment([pos2(rc.max.x - 1.0, rc.min.y + 4.0), pos2(rc.max.x - 1.0, rc.max.y - 4.0)], Stroke::new(1.0_f32, winui::pal().border_soft));
        // Resize by dragging the column's right edge.
        let grip = Rect::from_min_max(pos2(rc.max.x - 4.0, rc.min.y), pos2(rc.max.x + 3.0, rc.max.y));
        let g = ui.interact(grip, ui.id().with(("grip", i)), Sense::drag());
        if g.hovered() || g.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if g.dragged() {
            app.main.widths[i] = (app.main.widths[i] + g.drag_delta().x).clamp(40.0, 900.0);
        }
        x += w;
    }

    // Rows.
    let body = Rect::from_min_max(pos2(full.min.x, full.min.y + HEADER), full.max);
    // A click on the empty area clears the selection (under the rows, which take their own clicks).
    let empty = ui.interact(body, ui.id().with("empty"), Sense::click());
    if empty.clicked() && !ui.input(|i| i.modifiers.command) {
        app.main.selected.clear();
    }
    let mut any_busy = false;
    let mut context_target: Option<u64> = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, ROW, ids.len().max(1), |ui, range| {
            if ids.is_empty() {
                let rc = ui.max_rect();
                ui.painter().text(pos2(rc.center().x, rc.min.y + 60.0), Align2::CENTER_CENTER, "No downloads yet. Click Add URL, or use the Download button on any video in your browser.", winui::font(), winui::MUTED());
                return;
            }
            let total_w: f32 = app.main.widths.iter().sum::<f32>().max(ui.available_width());
            for row in range {
                let Some(id) = ids.get(row).copied() else { continue };
                let Some(item) = app.list.get(id).cloned() else { continue };
                let (rc, resp) = ui.allocate_exact_size(vec2(total_w, ROW), Sense::click_and_drag());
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
                    let w = app.main.widths[i];
                    let cell = Rect::from_min_size(pos2(cx, rc.min.y), vec2(w, ROW));
                    let clip = p.with_clip_rect(cell.shrink2(vec2(2.0, 0.0)).intersect(body));
                    let text = |s: &str, color: Color32| {
                        let shown = winui::shorten(&clip, s, w - 14.0);
                        clip.text(pos2(cell.min.x + 8.0, cell.center().y), Align2::LEFT_CENTER, shown, winui::font(), color);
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
                                let bar = Rect::from_min_size(pos2(cell.min.x + 6.0, cell.center().y - 7.0), vec2(w - 12.0, 14.0));
                                let frac = fig.fraction.filter(|f| *f >= 0.0).map(|f| f as f32);
                                if item.status == Status::Downloading {
                                    winui::progress_bar(&clip, bar, frac, now);
                                } else {
                                    paused_bar(&clip, bar, frac.unwrap_or(0.0));
                                }
                                let label_color = if item.status == Status::Downloading && frac.unwrap_or(0.0) > 0.45 { winui::pal().on_accent } else { winui::TEXT() };
                                clip.text(bar.center(), Align2::CENTER_CENTER, winui::shorten(&clip, &fig.status, w - 16.0), winui::font(), label_color);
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
    });
    let _ = context_target;
    if any_busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
    }
}

fn paused_bar(p: &egui::Painter, rc: Rect, f: f32) {
    let radius = CornerRadius::same(4);
    p.rect_filled(rc, radius, winui::pal().track);
    p.rect_stroke(rc, radius, Stroke::new(1.0_f32, winui::pal().border), StrokeKind::Inside);
    if f > 0.0 {
        let fill = Rect::from_min_size(rc.min + vec2(1.0, 1.0), vec2((rc.width() - 2.0) * f.min(1.0), rc.height() - 2.0));
        winui::gradient_rect(p, fill, Color32::from_rgb(0xf2, 0xc0, 0x5a), Color32::from_rgb(0xd9, 0x96, 0x1c));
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
