//! Windows of their own (a dialog, a progress window, Download complete): each is a separate
//! window on the desktop, drawn in the app's one pass.

use egui::{Pos2, Ui};

pub enum Outcome<T> {
    Open,
    Done(T),
    Closed,
}

impl<T> Outcome<T> {
    pub fn is_open(&self) -> bool {
        matches!(self, Outcome::Open)
    }
}

pub fn app_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/mdm-32.png"))
            .map(|i| i.to_rgba8())
            .ok();
        std::sync::Arc::new(match img {
            Some(i) => egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() },
            None => egui::IconData::default(),
        })
    })
    .clone()
}

/// Where a new window opens: centred on the screen, each next one a little lower.
fn first_position(ctx: &egui::Context, key: egui::Id, client: [f32; 2], nth: usize) -> Pos2 {
    if let Some(p) = ctx.data(|d| d.get_temp::<Pos2>(key)) {
        return p;
    }
    let screen = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1366.0, 768.0));
    let p = Pos2::new(
        ((screen.x - client[0]) / 2.0).max(0.0) + nth as f32 * 24.0,
        ((screen.y - client[1]) / 2.5).max(0.0) + nth as f32 * 24.0,
    );
    ctx.data_mut(|d| d.insert_temp(key, p));
    p
}

/// A fixed-size window `client` points inside. `body` gets the window's top left.
pub fn window<T>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    client: [f32; 2],
    minimize: bool,
    bg: egui::Color32,
    body: impl FnMut(&mut Ui, Pos2) -> Outcome<T>,
) -> Outcome<T> {
    window_ex(ctx, id, title, client, minimize, bg, 0, false, body)
}

/// [`window`], `nth` of its kind open at once (placed a little apart), `topmost` above other
/// programs' windows (Download complete, as IDM's).
#[allow(clippy::too_many_arguments)]
pub fn window_ex<T>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    client: [f32; 2],
    minimize: bool,
    bg: egui::Color32,
    nth: usize,
    topmost: bool,
    mut body: impl FnMut(&mut Ui, Pos2) -> Outcome<T>,
) -> Outcome<T> {
    let vid = egui::ViewportId::from_hash_of(("win", id));
    let pos = first_position(ctx, egui::Id::new(("win-pos", id)), client, nth);
    let mut builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(client)
        .with_position(pos)
        .with_resizable(false)
        .with_maximize_button(false)
        .with_minimize_button(minimize)
        .with_icon(app_icon());
    if topmost {
        builder = builder.with_window_level(egui::WindowLevel::AlwaysOnTop);
    }
    let mut out = Outcome::Open;
    ctx.show_viewport_immediate(vid, builder, |ctx, _class| {
        crate::ui::theme::title_bar(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            out = Outcome::Closed;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(bg))
            .show(ctx, |ui| {
                let o = ui.max_rect().min;
                let r = body(ui, o);
                if !r.is_open() {
                    out = r;
                }
            });
    });
    out
}

/// A window the user can resize: `body` gets its top left and its size now.
pub fn sizable_window<T>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    start: [f32; 2],
    least: [f32; 2],
    bg: egui::Color32,
    mut body: impl FnMut(&mut Ui, Pos2, egui::Vec2) -> Outcome<T>,
) -> Outcome<T> {
    let vid = egui::ViewportId::from_hash_of(("win", id));
    let pos = first_position(ctx, egui::Id::new(("win-pos", id)), start, 0);
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(start)
        .with_min_inner_size(least)
        .with_position(pos)
        .with_icon(app_icon());
    let mut out = Outcome::Open;
    ctx.show_viewport_immediate(vid, builder, |ctx, _class| {
        crate::ui::theme::title_bar(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            out = Outcome::Closed;
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ctx, |ui| {
            let rc = ui.max_rect();
            let r = body(ui, rc.min, rc.size());
            if !r.is_open() {
                out = r;
            }
        });
    });
    out
}

/// Bring window `id` to the front.
pub fn raise(ctx: &egui::Context, id: &str) {
    let vid = egui::ViewportId::from_hash_of(("win", id));
    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
}

/// Forget where a window was (it opens centred next time).
pub fn forget(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| d.remove::<Pos2>(egui::Id::new(("win-pos", id))));
}
