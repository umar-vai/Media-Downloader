//! The app's own controls, drawn at fixed places in a window as Windows' classic dialogs are
//! (positions in points from the window's top left; text placed by its baseline). The look is
//! version 7's (light dialog grey, white fields, blue focus) in the colours of the theme.

use std::path::PathBuf;

use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::motion::{self, Curve};

/// Corners: controls, panels and popups, and a check box's small square.
pub const CONTROL: CornerRadius = CornerRadius::same(4);
pub const PANEL: CornerRadius = CornerRadius::same(6);
pub const SMALL: CornerRadius = CornerRadius::same(3);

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

/// A check box's or radio button's words, level with its box.
fn caption_at(p: &Painter, b: Rect, s: &str, enabled: bool) {
    p.text(pos2(b.max.x + 6.0, b.center().y), Align2::LEFT_CENTER, s, font(), label_color(enabled));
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

/// The ring around the control the keyboard is on (Tab).
pub fn focus_ring(ui: &Ui, resp: &Response, rc: Rect, radius: CornerRadius) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rc.expand(1.0), radius, Stroke::new(2.0_f32, ACCENT()), StrokeKind::Outside);
        // Enter presses this one, not the window's default button.
        ui.data_mut(|d| d.insert_temp(resp.id.with("takes-enter"), true));
    }
}

/// A push button. Its label is centred. It answers the moment it is pressed: a little smaller,
/// and back when let go.
pub fn button(ui: &mut Ui, rc: Rect, label: &str, kind: ButtonKind, _focus_rect: bool, _mnemonic: Option<usize>) -> Response {
    let enabled = kind != ButtonKind::Disabled;
    let resp = ui.interact(rc, ui.id().with(("btn", label, rc.min.x as i32, rc.min.y as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let down = enabled && resp.is_pointer_button_down_on();
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let size = motion::press(ui.ctx(), resp.id, down);
    let c = pal();
    let (face, edge, ink) = match kind {
        ButtonKind::Accent => (if down { c.accent_down } else { motion::mix(c.accent, c.accent_hot, hot) }, c.accent_edge, c.on_accent),
        ButtonKind::Disabled => (c.field_off, c.border_soft, c.disabled),
        _ => {
            let rest = if kind == ButtonKind::Default { c.accent } else { c.button_edge };
            (if down { c.select } else { motion::mix(c.button, c.hover, hot) }, motion::mix(rest, c.accent, hot), c.text)
        }
    };
    motion::scaled(ui, rc.center(), size, |ui| {
        let p = ui.painter();
        p.rect_filled(rc, CONTROL, face);
        p.rect_stroke(rc, CONTROL, Stroke::new(if kind == ButtonKind::Default { 1.5_f32 } else { 1.0 }, edge), StrokeKind::Inside);
        let shown = shorten(p, label, rc.width() - 8.0);
        p.text(rc.center(), Align2::CENTER_CENTER, shown, font(), ink);
    });
    focus_ring(ui, &resp, rc, CONTROL);
    resp
}

/// [`button`], greyed when it can do nothing now.
pub fn button_if(ui: &mut Ui, rc: Rect, label: &str, enabled: bool, kind: ButtonKind) -> Response {
    button(ui, rc, label, if enabled { kind } else { ButtonKind::Disabled }, false, None)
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
    let b = Rect::from_min_size(box_min, vec2(13.0, 13.0));
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let on = motion::toward(ui.ctx(), resp.id.with("on"), if *checked { 1.0 } else { 0.0 }, motion::PRESS, Curve::Out);
    let size = motion::press(ui.ctx(), resp.id, enabled && resp.is_pointer_button_down_on());
    motion::scaled(ui, b.center(), size, |ui| {
        let p = ui.painter();
        p.rect_filled(b, SMALL, if enabled { FIELD() } else { pal().field_off });
        p.rect_stroke(b, SMALL, Stroke::new(1.0_f32, motion::mix(pal().check_edge, ACCENT(), if enabled { hot } else { 0.0 })), StrokeKind::Inside);
        if on > 0.0 {
            let mut p = p.clone();
            p.multiply_opacity(on);
            p.rect_filled(b, SMALL, if enabled { motion::mix(ACCENT(), pal().accent_hot, hot) } else { pal().disabled });
            let tick = [b.min + vec2(3.0, 6.5), b.min + vec2(5.5, 9.0), b.min + vec2(10.0, 3.5)];
            p.add(egui::Shape::line(tick.to_vec(), Stroke::new(1.6_f32, pal().on_accent)));
        }
    });
    caption_at(ui.painter(), b, caption, enabled);
    focus_ring(ui, &resp, area, SMALL);
    resp
}

/// A round option button; true when clicked (it becomes the chosen one).
pub fn radio(ui: &mut Ui, at: Pos2, on: bool, caption: &str, enabled: bool) -> bool {
    let tw = text_width(ui.painter(), caption);
    let area = Rect::from_min_size(at - vec2(2.0, 2.0), vec2(13.0 + 8.0 + tw + 4.0, 17.0));
    let resp = ui.interact(area, ui.id().with(("radio", caption, at.x as i32, at.y as i32)), if enabled { Sense::click() } else { Sense::hover() });
    let c = at + vec2(6.5, 6.5);
    let hot = motion::hover(ui.ctx(), resp.id, enabled && resp.hovered());
    let k = motion::toward(ui.ctx(), resp.id.with("on"), if on { 1.0 } else { 0.0 }, motion::PRESS, Curve::Out);
    let size = motion::press(ui.ctx(), resp.id, enabled && resp.is_pointer_button_down_on());
    motion::scaled(ui, c, size, |ui| {
        let p = ui.painter();
        p.circle_filled(c, 6.5, if enabled { FIELD() } else { pal().field_off });
        let ink = if enabled { ACCENT() } else { pal().disabled };
        p.circle_stroke(c, 6.5, Stroke::new(1.0_f32, motion::mix(pal().check_edge, ink, k.max(if enabled { hot } else { 0.0 }))));
        if k > 0.0 {
            p.circle_filled(c, if motion::reduced() { 3.5 } else { 2.5 + k }, ink.gamma_multiply(k));
        }
    });
    caption_at(ui.painter(), Rect::from_center_size(c, vec2(13.0, 13.0)), caption, enabled);
    focus_ring(ui, &resp, area, SMALL);
    enabled && resp.clicked()
}

/// An item of a list: its name and, after a tab, what stands at the right.
fn two_sides(item: &str) -> (&str, &str) {
    item.split_once('\t').unwrap_or((item, ""))
}

/// A drop-down list: the box shows `items[selected]`; the index chosen this frame. The list grows
/// out of the box (upward when there is no room below), and turns back if clicked again halfway.
/// On the keyboard: Tab to it, then the up and down arrows. What follows a tab in an item stands
/// at the right, muted.
pub fn combo_light(ui: &mut Ui, rc: Rect, items: &[&str], selected: usize, enabled: bool, id: &str) -> Option<usize> {
    const ROW: f32 = 24.0;
    const PAD: f32 = 4.0;
    let key = egui::Id::new(("combo", id));
    let resp = ui.interact(rc, key.with("box"), if enabled { Sense::click() } else { Sense::hover() });
    let was_open = enabled && ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let mut open = was_open;
    let mut chosen = None;
    let mut keyboard = false;
    if resp.clicked() {
        open = !open;
        keyboard = !ui.input(|i| i.pointer.any_released());
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let (up, down) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)));
        if up && selected > 0 {
            chosen = Some(selected - 1);
        } else if down && selected + 1 < items.len() {
            chosen = Some(selected + 1);
        }
    }

    let hot = motion::hover(ui.ctx(), resp.id, enabled && (resp.hovered() || open));
    let p = ui.painter();
    p.rect_filled(rc, CONTROL, if enabled { FIELD() } else { pal().field_off });
    p.rect_stroke(rc, CONTROL, Stroke::new(1.0_f32, if enabled { motion::mix(FIELD_EDGE(), ACCENT(), hot) } else { pal().border_soft }), StrokeKind::Inside);
    let (name, detail) = two_sides(items.get(selected).copied().unwrap_or(""));
    let side = if detail.is_empty() { 0.0 } else { text_width(p, detail) + 16.0 };
    let shown = shorten(p, name, rc.width() - 30.0 - side);
    p.text(pos2(rc.max.x - 32.0, rc.center().y), Align2::RIGHT_CENTER, detail, font(), if enabled { MUTED() } else { label_color(false) });
    p.text(pos2(rc.min.x + 8.0, rc.center().y), Align2::LEFT_CENTER, shown, font(), label_color(enabled));
    let a = pos2(rc.max.x - 13.0, rc.center().y);
    p.add(egui::Shape::line(
        vec![a + vec2(-3.5, -1.75), a + vec2(0.0, 1.75), a + vec2(3.5, -1.75)],
        Stroke::new(1.4_f32, if enabled { pal().arrow } else { pal().disabled }),
    ));
    focus_ring(ui, &resp, rc, CONTROL);

    let grown = key.with("grown");
    let target = |open: bool| if open { 1.0 } else { 0.0 };
    if keyboard {
        motion::snap(ui.ctx(), grown, target(open));
    }
    let k = motion::toward(ui.ctx(), grown, target(open), if open { motion::POPUP_IN } else { motion::POPUP_OUT }, Curve::Out);
    if open || k > 0.0 {
        let screen = ui.ctx().input(|i| i.content_rect());
        let want = items.len() as f32 * ROW + 2.0 * PAD;
        let (below, above) = (screen.max.y - rc.max.y - 6.0, rc.min.y - screen.min.y - 6.0);
        let up = want > below && above > below;
        let height = want.min(if up { above } else { below }).min(320.0).max(ROW + 2.0 * PAD);
        let top = if up { rc.min.y - 3.0 - height } else { rc.max.y + 3.0 };
        let list = Rect::from_min_size(pos2(rc.min.x, top), vec2(rc.width(), height));
        let size = if motion::reduced() { 1.0 } else { motion::POPUP_FROM + (1.0 - motion::POPUP_FROM) * k };
        let origin = pos2(rc.center().x, if up { list.max.y } else { list.min.y });
        let just_opened = open && !was_open;
        egui::Area::new(key.with("list"))
            .order(egui::Order::Foreground)
            .fixed_pos(list.min)
            .constrain(false)
            .fade_in(false)
            // Closing, it lets clicks through at once.
            .interactable(open)
            .show(ui.ctx(), |ui| {
                ui.set_opacity(k);
                motion::scaled(ui, origin, size, |ui| {
                    ui.painter().add(ui.visuals().popup_shadow.as_shape(list, PANEL));
                    ui.painter().rect_filled(list, PANEL, FIELD());
                    ui.painter().rect_stroke(list, PANEL, Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
                    ui.allocate_rect(list, if open { Sense::CLICK } else { Sense::hover() });
                    let inner = list.shrink(PAD);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::ScrollArea::vertical().id_salt(key).max_height(inner.height()).auto_shrink([false, false]).show(ui, |ui| {
                            for (i, it) in items.iter().enumerate() {
                                let (row, r) = ui.allocate_exact_size(vec2(inner.width(), ROW), if open { Sense::CLICK } else { Sense::hover() });
                                if i == selected && just_opened {
                                    r.scroll_to_me(Some(egui::Align::Center));
                                }
                                let p = ui.painter();
                                if open && r.hovered() {
                                    p.rect_filled(row, CONTROL, if r.is_pointer_button_down_on() { pal().select } else { pal().hover_strong });
                                }
                                if i == selected {
                                    let t = pos2(row.max.x - 16.0, row.center().y);
                                    p.add(egui::Shape::line(vec![t + vec2(-3.5, 0.0), t + vec2(-1.0, 2.5), t + vec2(4.0, -3.0)], Stroke::new(1.6_f32, ACCENT())));
                                }
                                let (name, detail) = two_sides(it);
                                let side = if detail.is_empty() { 0.0 } else { text_width(p, detail) + 16.0 };
                                let shown = shorten(p, name, row.width() - 32.0 - side);
                                let cut = shown != name;
                                // Under the box's own, left of the tick.
                                p.text(pos2(row.max.x - 32.0 + PAD, row.center().y), Align2::RIGHT_CENTER, detail, font(), MUTED());
                                p.text(pos2(row.min.x + 6.0, row.center().y), Align2::LEFT_CENTER, shown, font(), TEXT());
                                if r.clicked() {
                                    chosen = Some(i);
                                    open = false;
                                }
                                if cut {
                                    r.on_hover_text(name);
                                }
                            }
                        });
                    });
                });
            });
        let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !list.contains(p) && !rc.contains(p)));
        if outside {
            open = false;
        }
        // Escape closes the list, not its window.
        if open && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            open = false;
            motion::snap(ui.ctx(), grown, 0.0);
        }
        if was_open != open {
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|d| d.insert_temp(key, open));
    chosen
}

/// A one-line text box; its response (changed when typed in).
pub fn text_field(ui: &mut Ui, rc: Rect, value: &mut String, id: impl std::hash::Hash, enabled: bool) -> Response {
    let p = ui.painter();
    p.rect_filled(rc, CONTROL, if enabled { FIELD() } else { pal().field_off });
    let edit = egui::TextEdit::singleline(value)
        .id(egui::Id::new(("field", id)))
        .frame(false)
        .font(font())
        .text_color(label_color(enabled))
        .margin(egui::Margin::symmetric(6, 3))
        .vertical_align(egui::Align::Center);
    let resp = ui.add_enabled_ui(enabled, |ui| ui.put(rc, edit)).inner;
    field_edge(ui, &resp, rc, enabled);
    resp
}

/// A many-line text box.
pub fn text_area(ui: &mut Ui, rc: Rect, value: &mut String, id: impl std::hash::Hash) -> Response {
    ui.painter().rect_filled(rc, CONTROL, FIELD());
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
    field_edge(ui, &resp, rc, true);
    resp
}

/// A text box's edge: the accent colour while it is typed in.
fn field_edge(ui: &Ui, resp: &Response, rc: Rect, enabled: bool) {
    let focus = resp.has_focus();
    let hot = motion::hover(ui.ctx(), resp.id, enabled && (focus || resp.hovered()));
    let edge = match (enabled, focus) {
        (false, _) => pal().border_soft,
        (_, true) => ACCENT(),
        _ => motion::mix(FIELD_EDGE(), TEXT(), hot * 0.4),
    };
    ui.painter().rect_stroke(rc, CONTROL, Stroke::new(if focus { 2.0_f32 } else { 1.0 }, edge), StrokeKind::Inside);
}

/// A read-only box whose text can be selected and copied.
pub fn readonly_field(ui: &mut Ui, rc: Rect, value: &str, id: impl std::hash::Hash) -> Response {
    let mut s = value.to_string();
    ui.painter().rect_filled(rc, CONTROL, pal().readonly);
    let edit = egui::TextEdit::singleline(&mut s)
        .id(egui::Id::new(("ro", id)))
        .frame(false)
        .font(font())
        .text_color(TEXT())
        .margin(egui::Margin::symmetric(6, 3))
        .vertical_align(egui::Align::Center);
    let resp = ui.put(rc, edit);
    ui.painter().rect_stroke(rc, CONTROL, Stroke::new(1.0_f32, pal().border), StrokeKind::Inside);
    resp
}

/// A frame with a caption on its top edge (Windows' group box).
pub fn group(p: &Painter, rc: Rect, caption: &str) {
    p.rect_stroke(rc, PANEL, Stroke::new(1.0_f32, pal().border_soft), StrokeKind::Inside);
    let w = text_width(p, caption);
    p.rect_filled(Rect::from_min_size(pos2(rc.min.x + 8.0, rc.min.y - 7.0), vec2(w + 8.0, 14.0)), CornerRadius::ZERO, BG());
    text(p, rc.min.x + 12.0, rc.min.y + 4.0, caption, ACCENT());
}

/// A level meter (the recorders' sound levels).
pub fn meter(p: &Painter, rc: Rect, fraction: f32) {
    let c = if fraction > 0.9 { ERROR() } else if fraction > 0.7 { pal().warn } else { SUCCESS() };
    bar(p, rc, 0.0, fraction, c);
}

/// A rounded track, filled with `color` from one fraction to another.
pub fn bar(p: &Painter, rc: Rect, from: f32, to: f32, color: Color32) {
    let radius = CornerRadius::same((rc.height() / 2.0).min(4.0) as u8);
    p.rect_filled(rc, radius, pal().track);
    let (from, to) = (from.clamp(0.0, 1.0), to.clamp(0.0, 1.0));
    if to > from {
        // The whole bar, seen through a window of what is done: its ends stay round.
        p.with_clip_rect(part_of(rc, from, to).intersect(p.clip_rect())).rect_filled(rc, radius, color);
    }
}

fn part_of(rc: Rect, from: f32, to: f32) -> Rect {
    Rect::from_min_max(pos2(rc.min.x + rc.width() * from, rc.min.y), pos2(rc.min.x + rc.width() * to, rc.max.y))
}

/// A progress bar. It moves only as the download does. `None`: a part of it runs along (size not
/// known).
pub fn progress_bar(p: &Painter, rc: Rect, fraction: Option<f32>, time: f64) {
    let (from, to) = match fraction {
        Some(f) => (0.0, f),
        None => {
            let t = (time * 0.8).fract() as f32;
            (t * 1.3 - 0.3, t * 1.3)
        }
    };
    bar(p, rc, from, to, pal().bar_bottom);
}

/// Text over a bar filled to `fraction` with `fill`: each letter in the ink that reads on what
/// is under it, also where the bar's end crosses it.
pub fn bar_text(p: &Painter, rc: Rect, fraction: f32, fill: Color32, s: &str) {
    let f = fraction.clamp(0.0, 1.0);
    let on = crate::ui::theme::ink_on(fill);
    for (part, ink) in [(part_of(rc, 0.0, f), on), (part_of(rc, f, 1.0), TEXT())] {
        p.with_clip_rect(part.intersect(p.clip_rect())).text(rc.center(), Align2::CENTER_CENTER, s, font(), ink);
    }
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

/// Enter, for the window's default button: not when the keyboard is on another control, which
/// takes it (Tab to Cancel and Enter is Cancel).
pub fn enter_pressed(ui: &Ui) -> bool {
    let taken = ui.memory(|m| m.focused()).is_some_and(|f| ui.data(|d| d.get_temp::<bool>(f.with("takes-enter")).unwrap_or(false)));
    !taken && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.is_none())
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

/// Tabs along a window's top (Options): the index shown. The line under the chosen one slides to
/// the next.
pub fn tabs(ui: &mut Ui, o: Pos2, y: f32, names: &[&str], current: &mut usize) {
    let id = ui.id().with("tabs");
    let h = 26.0;
    let mut x = o.x + 10.0;
    let mut places = Vec::new();
    let mut keyboard = false;
    for (i, n) in names.iter().enumerate() {
        let w = text_width(ui.painter(), n) + 24.0;
        let rc = Rect::from_min_size(pos2(x, o.y + y), vec2(w, h));
        let resp = ui.interact(rc, id.with(i), Sense::click());
        if resp.clicked() {
            *current = i;
            keyboard = !ui.input(|i| i.pointer.any_released());
        }
        let hot = motion::hover(ui.ctx(), resp.id, resp.hovered());
        ui.painter().rect_filled(rc.shrink2(vec2(1.0, 2.0)), CONTROL, pal().hover.gamma_multiply(hot));
        focus_ring(ui, &resp, rc.shrink2(vec2(2.0, 3.0)), CONTROL);
        places.push((rc, hot));
        x += w;
    }
    for (i, n) in names.iter().enumerate() {
        let (rc, hot) = places[i];
        let on = motion::toward(ui.ctx(), id.with(("on", i)), if *current == i { 1.0 } else { hot }, motion::HOVER, Curve::Ease);
        ui.painter().text(rc.center(), Align2::CENTER_CENTER, n, font(), motion::mix(MUTED(), TEXT(), on));
    }
    let Some((at, _)) = places.get(*current) else { return };
    let (left, right) = (at.min.x - o.x, at.max.x - o.x);
    if keyboard {
        motion::snap(ui.ctx(), id.with("left"), left);
        motion::snap(ui.ctx(), id.with("right"), right);
    }
    let left = motion::slide(ui.ctx(), id.with("left"), left, motion::MOVE, Curve::InOut) + o.x;
    let right = motion::slide(ui.ctx(), id.with("right"), right, motion::MOVE, Curve::InOut) + o.x;
    ui.painter().rect_filled(Rect::from_min_max(pos2(left + 10.0, at.max.y - 2.0), pos2(right - 10.0, at.max.y)), CornerRadius::same(1), ACCENT());
}

/// The white page under [`tabs`].
pub fn tab_page(p: &Painter, rc: Rect) {
    p.rect_filled(rc, PANEL, FIELD());
    p.rect_stroke(rc, PANEL, Stroke::new(1.0_f32, pal().border_soft), StrokeKind::Inside);
}

/// A hyperlink-looking text; true when clicked.
pub fn link(ui: &mut Ui, x: f32, baseline: f32, s: &str) -> bool {
    let p = ui.painter().clone();
    let rc = p.text(pos2(x, baseline - 10.0), Align2::LEFT_TOP, s, font(), Color32::TRANSPARENT);
    let resp = ui.interact(rc, ui.id().with(("link", s, x as i32, baseline as i32)), Sense::click());
    let c = motion::mix(pal().link, pal().link_hot, motion::hover(ui.ctx(), resp.id, resp.hovered()));
    focus_ring(ui, &resp, rc.expand(1.0), SMALL);
    text(&p, x, baseline, s, c);
    if resp.hovered() {
        p.line_segment([pos2(rc.min.x, baseline + 2.0), pos2(rc.max.x, baseline + 2.0)], Stroke::new(1.0_f32, c));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}
