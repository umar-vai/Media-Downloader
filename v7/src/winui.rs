//! The app's own controls, drawn at fixed places in a window as Windows' classic dialogs are
//! (positions in points from the window's top left; text placed by its baseline). The look is
//! version 7's (light dialog grey, white fields, blue focus) in the colours of the theme.

use std::path::PathBuf;

use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// The theme's colours (Options → General → Theme).
pub fn pal() -> crate::ui::theme::Palette {
    crate::ui::theme::pal()
}

#[allow(non_snake_case)]
pub fn BG() -> Color32 {
    pal().bg
}
#[allow(non_snake_case)]
pub fn TEXT() -> Color32 {
    pal().text
}
#[allow(non_snake_case)]
pub fn MUTED() -> Color32 {
    pal().muted
}
#[allow(non_snake_case)]
pub fn FIELD() -> Color32 {
    pal().field
}
#[allow(non_snake_case)]
pub fn FIELD_EDGE() -> Color32 {
    pal().field_edge
}
#[allow(non_snake_case)]
pub fn ACCENT() -> Color32 {
    pal().accent
}
#[allow(non_snake_case)]
pub fn ERROR() -> Color32 {
    pal().error
}
#[allow(non_snake_case)]
pub fn SUCCESS() -> Color32 {
    pal().success
}
#[allow(non_snake_case)]
pub fn STATUS_BLUE() -> Color32 {
    pal().status
}

pub fn font() -> FontId {
    FontId::proportional(12.0)
}

pub fn bold() -> FontId {
    FontId::new(12.0, egui::FontFamily::Name("bold".into()))
}

pub fn r(o: Pos2, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(o + vec2(x, y), vec2(w, h))
}

/// Text at `x`, its baseline at `baseline`.
pub fn text(p: &Painter, x: f32, baseline: f32, s: &str, color: Color32) -> Rect {
    p.text(pos2(x, baseline - 10.0), Align2::LEFT_TOP, s, font(), color)
}

pub fn text_bold(p: &Painter, x: f32, baseline: f32, s: &str, color: Color32) -> Rect {
    p.text(pos2(x, baseline - 10.0), Align2::LEFT_TOP, s, bold(), color)
}

pub fn text_width(p: &Painter, s: &str) -> f32 {
    p.layout_no_wrap(s.to_string(), font(), Color32::BLACK).size().x
}

pub fn label_color(enabled: bool) -> Color32 {
    if enabled { TEXT() } else { pal().disabled }
}

pub fn label(p: &Painter, x: f32, baseline: f32, s: &str, enabled: bool) -> Rect {
    text(p, x, baseline, s, if enabled { TEXT() } else { pal().disabled })
}

/// `s` cut with "..." to end before `right`; the whole text on hover.
pub fn fit(
    ui: &Ui,
    p: &Painter,
    x: f32,
    baseline: f32,
    s: &str,
    color: Color32,
    right: f32,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> Rect {
    let room = (right - x).max(10.0);
    let shown = shorten(p, s, room);
    let rc = text(p, x, baseline, &shown, color);
    if shown != s {
        let resp = ui.interact(rc, egui::Id::new(("fit", id)), Sense::hover());
        resp.on_hover_text(s);
    }
    rc
}

pub fn shorten(p: &Painter, s: &str, room: f32) -> String {
    if text_width(p, s) <= room {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect::<String>() + "...";
        if text_width(p, &t) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "..."
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Normal,
    Default,
    Disabled,
    Accent,
}

/// A push button. Its label is centred.
pub fn button(ui: &mut Ui, rc: Rect, label: &str, kind: ButtonKind, _focus_rect: bool, _mnemonic: Option<usize>) -> Response {
    let enabled = kind != ButtonKind::Disabled;
    let resp = ui.interact(rc, ui.id().with(("btn", label, rc.min.x as i32, rc.min.y as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let (hot, down) = (enabled && resp.hovered(), enabled && resp.is_pointer_button_down_on());
    let (face, edge) = match kind {
        ButtonKind::Accent => (
            if down { pal().accent_down } else if hot { pal().accent_hot } else { ACCENT() },
            pal().accent_edge,
        ),
        _ if !enabled => (pal().field_off, pal().border_soft),
        _ if down => (pal().select, pal().accent_down),
        _ if hot => (pal().hover, pal().accent),
        ButtonKind::Default => (pal().button, ACCENT()),
        _ => (pal().button, pal().button_edge),
    };
    p.rect_filled(rc, CornerRadius::same(3), face);
    p.rect_stroke(rc, CornerRadius::same(3), Stroke::new(if kind == ButtonKind::Default { 1.5_f32 } else { 1.0 }, edge), StrokeKind::Inside);
    let ink = match kind {
        ButtonKind::Accent => pal().on_accent,
        ButtonKind::Disabled => pal().disabled,
        _ => TEXT(),
    };
    p.text(rc.center(), Align2::CENTER_CENTER, label, font(), ink);
    if enabled && hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    resp
}

/// A check box with its caption after it; clicking either toggles it.
pub fn checkbox(ui: &mut Ui, box_min: Pos2, checked: &mut bool, caption: &str, enabled: bool) -> Response {
    let tw = text_width(ui.painter(), caption);
    let area = Rect::from_min_size(box_min - vec2(2.0, 2.0), vec2(13.0 + 8.0 + tw + 4.0, 17.0));
    let mut resp = ui.interact(area, ui.id().with(("chk", caption, box_min.x as i32, box_min.y as i32)), if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    let p = ui.painter();
    let b = Rect::from_min_size(box_min, vec2(13.0, 13.0));
    let hot = enabled && resp.hovered();
    if *checked {
        p.rect_filled(b, CornerRadius::same(2), if enabled { if hot { pal().accent_hot } else { ACCENT() } } else { pal().disabled });
        let pts = [b.min + vec2(3.0, 6.5), b.min + vec2(5.5, 9.0), b.min + vec2(10.0, 3.5)];
        p.line_segment([pts[0], pts[1]], Stroke::new(1.6_f32, pal().on_accent));
        p.line_segment([pts[1], pts[2]], Stroke::new(1.6_f32, pal().on_accent));
    } else {
        p.rect_filled(b, CornerRadius::same(2), FIELD());
        p.rect_stroke(b, CornerRadius::same(2), Stroke::new(1.0_f32, if hot { ACCENT() } else { pal().check_edge }), StrokeKind::Inside);
    }
    label(p, box_min.x + 19.0, box_min.y + 11.0, caption, enabled);
    resp
}

/// A round option button; true when clicked (it becomes the chosen one).
pub fn radio(ui: &mut Ui, at: Pos2, on: bool, caption: &str, enabled: bool) -> bool {
    let tw = text_width(ui.painter(), caption);
    let area = Rect::from_min_size(at - vec2(2.0, 2.0), vec2(13.0 + 8.0 + tw + 4.0, 17.0));
    let resp = ui.interact(area, ui.id().with(("radio", caption, at.x as i32, at.y as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let c = at + vec2(6.5, 6.5);
    p.circle_filled(c, 6.5, FIELD());
    p.circle_stroke(c, 6.5, Stroke::new(1.0_f32, if on { ACCENT() } else { pal().check_edge }));
    if on {
        p.circle_filled(c, 3.5, if enabled { ACCENT() } else { pal().disabled });
    }
    label(p, at.x + 19.0, at.y + 11.0, caption, enabled);
    enabled && resp.clicked()
}

/// A drop-down list: the box shows `items[selected]`; the index chosen this frame.
pub fn combo_light(ui: &mut Ui, rc: Rect, items: &[&str], selected: usize, enabled: bool, id: &str) -> Option<usize> {
    let key = egui::Id::new(("combo", id));
    let resp = ui.interact(rc, key.with("box"), if enabled { Sense::click() } else { Sense::hover() });
    let mut open = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if resp.clicked() {
        open = !open;
    }
    let p = ui.painter();
    p.rect_filled(rc, CornerRadius::same(2), if enabled { FIELD() } else { pal().field_off });
    p.rect_stroke(rc, CornerRadius::same(2), Stroke::new(1.0_f32, if resp.hovered() || open { ACCENT() } else { FIELD_EDGE() }), StrokeKind::Inside);
    let shown = items.get(selected).copied().unwrap_or("");
    let room = rc.width() - 26.0;
    let s = shorten(p, shown, room);
    text(p, rc.min.x + 5.0, rc.center().y + 5.0, &s, if enabled { TEXT() } else { pal().disabled });
    let a = pos2(rc.max.x - 14.0, rc.center().y - 2.0);
    p.add(egui::Shape::convex_polygon(
        vec![a, a + vec2(8.0, 0.0), a + vec2(4.0, 4.5)],
        if enabled { pal().arrow } else { pal().disabled },
        Stroke::NONE,
    ));
    let mut chosen = None;
    if open {
        let row = 20.0;
        let height = (items.len() as f32 * row).min(320.0);
        let area = egui::Area::new(key.with("list"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(rc.min.x, rc.max.y + 1.0))
            .show(ui.ctx(), |ui| {
                let frame = Rect::from_min_size(ui.min_rect().min, vec2(rc.width(), height + 2.0));
                ui.painter().rect_filled(frame, CornerRadius::ZERO, FIELD());
                ui.painter().rect_stroke(frame, CornerRadius::ZERO, Stroke::new(1.0_f32, FIELD_EDGE()), StrokeKind::Inside);
                egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                    ui.set_width(rc.width());
                    for (i, it) in items.iter().enumerate() {
                        let (row_rc, r) = ui.allocate_exact_size(vec2(rc.width(), row), Sense::click());
                        if r.hovered() || i == selected {
                            ui.painter().rect_filled(row_rc.shrink(1.0), CornerRadius::ZERO, if r.hovered() { pal().hover_strong } else { pal().hover });
                        }
                        text(ui.painter(), row_rc.min.x + 6.0, row_rc.center().y + 5.0, it, TEXT());
                        if r.clicked() {
                            chosen = Some(i);
                        }
                    }
                });
            });
        let clicked_elsewhere = ui.input(|i| i.pointer.any_pressed())
            && !area.response.hovered()
            && !resp.hovered()
            && !area.response.rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default()));
        if chosen.is_some() || clicked_elsewhere || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(key, open));
    chosen
}

/// A one-line text box; its response (changed when typed in).
pub fn text_field(ui: &mut Ui, rc: Rect, value: &mut String, id: impl std::hash::Hash, enabled: bool) -> Response {
    let p = ui.painter();
    p.rect_filled(rc, CornerRadius::same(2), if enabled { FIELD() } else { pal().field_off });
    let edit = egui::TextEdit::singleline(value)
        .id(egui::Id::new(("field", id)))
        .frame(false)
        .font(font())
        .text_color(TEXT())
        .margin(egui::Margin::symmetric(4, 3))
        .vertical_align(egui::Align::Center);
    let resp = ui.add_enabled_ui(enabled, |ui| ui.put(rc, edit)).inner;
    let edge = if resp.has_focus() { ACCENT() } else { FIELD_EDGE() };
    ui.painter().rect_stroke(rc, CornerRadius::same(2), Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    if resp.has_focus() {
        ui.painter().line_segment([pos2(rc.min.x + 1.0, rc.max.y - 1.0), pos2(rc.max.x - 1.0, rc.max.y - 1.0)], Stroke::new(1.5_f32, ACCENT()));
    }
    resp
}

/// A many-line text box.
pub fn text_area(ui: &mut Ui, rc: Rect, value: &mut String, id: impl std::hash::Hash) -> Response {
    ui.painter().rect_filled(rc, CornerRadius::same(2), FIELD());
    let resp = ui
        .scope_builder(egui::UiBuilder::new().max_rect(rc.shrink(2.0)), |ui| {
            egui::ScrollArea::vertical().id_salt(("area-scroll", rc.min.x as i32)).show(ui, |ui| {
                ui.add_sized(
                    vec2(rc.width() - 16.0, rc.height() - 6.0),
                    egui::TextEdit::multiline(value).id(egui::Id::new(("area", id))).frame(false).font(font()).text_color(TEXT()),
                )
            })
            .inner
        })
        .inner;
    ui.painter().rect_stroke(rc, CornerRadius::same(2), Stroke::new(1.0_f32, if resp.has_focus() { ACCENT() } else { FIELD_EDGE() }), StrokeKind::Inside);
    resp
}

/// A read-only box whose text can be selected and copied.
pub fn readonly_field(ui: &mut Ui, rc: Rect, value: &str, id: impl std::hash::Hash) -> Response {
    let mut s = value.to_string();
    ui.painter().rect_filled(rc, CornerRadius::same(2), pal().readonly);
    let edit = egui::TextEdit::singleline(&mut s)
        .id(egui::Id::new(("ro", id)))
        .frame(false)
        .font(font())
        .text_color(TEXT())
        .margin(egui::Margin::symmetric(4, 3))
        .vertical_align(egui::Align::Center);
    let resp = ui.put(rc, edit);
    ui.painter().rect_stroke(rc, CornerRadius::same(2), Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
    resp
}

/// A frame with a caption on its top edge (Windows' group box).
pub fn group(p: &Painter, rc: Rect, caption: &str) {
    p.rect_stroke(rc, CornerRadius::same(3), Stroke::new(1.0_f32, pal().border_soft), StrokeKind::Inside);
    let w = text_width(p, caption);
    p.rect_filled(Rect::from_min_size(pos2(rc.min.x + 8.0, rc.min.y - 7.0), vec2(w + 8.0, 14.0)), CornerRadius::ZERO, BG());
    text(p, rc.min.x + 12.0, rc.min.y + 4.0, caption, ACCENT());
}

/// A level meter (the recorders' sound levels).
pub fn meter(p: &Painter, rc: Rect, fraction: f32) {
    p.rect_filled(rc, CornerRadius::same(2), pal().track);
    let f = fraction.clamp(0.0, 1.0);
    if f > 0.0 {
        let fill = Rect::from_min_size(rc.min, vec2(rc.width() * f, rc.height()));
        let c = if f > 0.9 { ERROR() } else if f > 0.7 { pal().warn } else { SUCCESS() };
        p.rect_filled(fill, CornerRadius::same(2), c);
    }
    p.rect_stroke(rc, CornerRadius::same(2), Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
}

/// A progress bar: Windows 11's thin rounded bar with a light sheen running over its filled
/// part while it moves. `None`: a bar that runs back and forth (size not known).
pub fn progress_bar(p: &Painter, rc: Rect, fraction: Option<f32>, time: f64) {
    let radius = CornerRadius::same((rc.height() / 2.0).min(4.0) as u8);
    p.rect_filled(rc, radius, pal().track);
    p.rect_stroke(rc, radius, Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
    let inner = rc.shrink(1.0);
    let (from, to) = match fraction {
        Some(f) => (0.0, f.clamp(0.0, 1.0)),
        None => {
            let t = (time * 0.6).fract() as f32;
            ((t * 1.4 - 0.4).max(0.0), (t * 1.4).min(1.0))
        }
    };
    if to <= from {
        return;
    }
    let fill = Rect::from_min_max(pos2(inner.min.x + inner.width() * from, inner.min.y), pos2(inner.min.x + inner.width() * to, inner.max.y));
    gradient_rect(p, fill, pal().bar_top, pal().bar_bottom);
    // The sheen: a lighter band gliding left to right over what is done.
    if fraction.is_some() && fill.width() > 12.0 {
        let w = (fill.width() * 0.3).clamp(30.0, 110.0);
        let t = (time * 0.65).fract() as f32;
        let x = fill.min.x - w + (fill.width() + w) * t;
        let clip = p.with_clip_rect(fill);
        let clear = Color32::from_rgba_unmultiplied(255, 255, 255, 0);
        let shine = Color32::from_rgba_unmultiplied(255, 255, 255, 80);
        side_gradient(&clip, Rect::from_min_max(pos2(x, fill.min.y), pos2(x + w / 2.0, fill.max.y)), clear, shine);
        side_gradient(&clip, Rect::from_min_max(pos2(x + w / 2.0, fill.min.y), pos2(x + w, fill.max.y)), shine, clear);
    }
}

/// A rectangle shaded from `left` to `right`.
pub fn side_gradient(p: &Painter, rc: Rect, left: Color32, right: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rc.left_top(), left);
    mesh.colored_vertex(rc.right_top(), right);
    mesh.colored_vertex(rc.left_bottom(), left);
    mesh.colored_vertex(rc.right_bottom(), right);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
}

/// A rectangle shaded from `top` to `bottom`.
pub fn gradient_rect(p: &Painter, rc: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rc.left_top(), top);
    mesh.colored_vertex(rc.right_top(), top);
    mesh.colored_vertex(rc.left_bottom(), bottom);
    mesh.colored_vertex(rc.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
}

pub fn escape_pressed(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Escape))
}

pub fn enter_pressed(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.is_none())
}

/// A system file dialog owned by the app's window in front (the one whose button was just
/// clicked). Without an owner it opened under "Download file info", which stays on top of
/// other windows, and clicking it didn't bring it up.
pub fn file_dialog(title: &str) -> rfd::FileDialog {
    let d = rfd::FileDialog::new().set_title(title);
    #[cfg(windows)]
    if let Some(owner) = Owner::foreground() {
        return d.set_parent(&owner);
    }
    d
}

/// A window of this app, as the file dialog's owner.
#[cfg(windows)]
struct Owner(std::num::NonZeroIsize);

#[cfg(windows)]
impl Owner {
    fn foreground() -> Option<Self> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        unsafe {
            let h = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            if h.is_null() || pid != std::process::id() {
                return None;
            }
            std::num::NonZeroIsize::new(h as isize).map(Owner)
        }
    }
}

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(self.0));
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}

#[derive(Clone, Default)]
struct PickSlot(std::sync::Arc<std::sync::Mutex<Option<Option<PathBuf>>>>);

/// Open a system file dialog beside the window (it doesn't freeze it); its answer comes from
/// [`picked`] with the same key.
pub fn start_pick(ctx: &egui::Context, key: &str, ask: impl FnOnce() -> Option<PathBuf> + Send + 'static) {
    let slot = PickSlot::default();
    let id = egui::Id::new(("pick", key));
    ctx.data_mut(|d| d.insert_temp(id, slot.clone()));
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let answer = ask();
        if let Ok(mut s) = slot.0.lock() {
            *s = Some(answer);
        }
        ctx.request_repaint();
    });
}

pub fn picked(ctx: &egui::Context, key: &str) -> Option<PathBuf> {
    let id = egui::Id::new(("pick", key));
    let slot = ctx.data(|d| d.get_temp::<PickSlot>(id))?;
    let answer = slot.0.lock().ok()?.take()?;
    ctx.data_mut(|d| d.remove::<PickSlot>(id));
    answer
}

pub fn picking(ctx: &egui::Context, key: &str) -> bool {
    ctx.data(|d| d.get_temp::<PickSlot>(egui::Id::new(("pick", key)))).is_some()
}

/// Tabs along a window's top (Options): the index shown.
pub fn tabs(ui: &mut Ui, o: Pos2, y: f32, names: &[&str], current: &mut usize) {
    let p = ui.painter().clone();
    let mut x = o.x + 10.0;
    let h = 24.0;
    for (i, n) in names.iter().enumerate() {
        let w = text_width(&p, n) + 22.0;
        let rc = Rect::from_min_size(pos2(x, o.y + y), vec2(w, h));
        let resp = ui.interact(rc, ui.id().with(("tab", i)), Sense::click());
        if resp.clicked() {
            *current = i;
        }
        let on = *current == i;
        if on {
            p.rect_filled(rc.expand2(vec2(0.0, 1.0)), CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, FIELD());
            p.rect_stroke(rc, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
            p.line_segment([pos2(rc.min.x + 1.0, rc.max.y), pos2(rc.max.x - 1.0, rc.max.y)], Stroke::new(2.0_f32, FIELD()));
            p.line_segment([pos2(rc.min.x + 2.0, rc.min.y + 1.0), pos2(rc.max.x - 2.0, rc.min.y + 1.0)], Stroke::new(2.0_f32, ACCENT()));
        } else if resp.hovered() {
            p.rect_filled(rc.shrink(1.0), CornerRadius::same(3), pal().hover);
        }
        text(&p, x + 11.0, o.y + y + 16.0, n, TEXT());
        x += w + 2.0;
    }
}

/// The white page under [`tabs`].
pub fn tab_page(p: &Painter, rc: Rect) {
    p.rect_filled(rc, CornerRadius::ZERO, FIELD());
    p.rect_stroke(rc, CornerRadius::ZERO, Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
}

/// A hyperlink-looking text; true when clicked.
pub fn link(ui: &mut Ui, x: f32, baseline: f32, s: &str) -> bool {
    let p = ui.painter().clone();
    let rc = p.text(pos2(x, baseline - 10.0), Align2::LEFT_TOP, s, font(), Color32::TRANSPARENT);
    let resp = ui.interact(rc, ui.id().with(("link", s, x as i32, baseline as i32)), Sense::click());
    let c = if resp.hovered() { pal().link_hot } else { pal().link };
    text(&p, x, baseline, s, c);
    if resp.hovered() {
        p.line_segment([pos2(rc.min.x, baseline + 2.0), pos2(rc.max.x, baseline + 2.0)], Stroke::new(1.0_f32, c));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}
