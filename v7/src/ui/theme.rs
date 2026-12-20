//! The look: Windows' own font (Segoe UI, with Bangla, Hindi, Arabic, Chinese... from the
//! system's fonts) and the colours of the theme chosen in Options (Light is IDM's: light grey
//! windows, white list, blue selection).

use std::sync::RwLock;

use egui::{Color32, FontData, FontDefinitions, FontFamily, Stroke};

fn system_font(names: &[&str]) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

/// The fonts, once at start.
pub fn fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut regular = Vec::new();
    if let Some(b) = system_font(&["segoeui.ttf"]) {
        fonts.font_data.insert("segoe".into(), FontData::from_owned(b).into());
        regular.push("segoe".to_string());
    }
    // Other scripts, as Windows has them.
    for (key, files, index) in [
        ("nirmala", &["Nirmala.ttc", "Nirmala.ttf", "NirmalaS.ttf"][..], 0u32),
        ("arabic", &["segoeui.ttf"][..], 0),
        ("cjk", &["msyh.ttc", "YuGothR.ttc", "malgun.ttf"][..], 0),
        ("symbol", &["seguisym.ttf"][..], 0),
        ("emoji", &["seguiemj.ttf"][..], 0),
    ] {
        if key == "arabic" {
            continue;
        }
        if let Some(b) = system_font(files) {
            let mut fd = FontData::from_owned(b);
            fd.index = index;
            fonts.font_data.insert(key.into(), fd.into());
            regular.push(key.to_string());
        }
    }
    let mut bold = Vec::new();
    if let Some(b) = system_font(&["segoeuib.ttf", "seguisb.ttf"]) {
        fonts.font_data.insert("segoe-bold".into(), FontData::from_owned(b).into());
        bold.push("segoe-bold".to_string());
    }
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    for (i, k) in regular.iter().enumerate() {
        prop.insert(i, k.clone());
    }
    let mut bold_family = bold;
    bold_family.extend(regular.iter().cloned());
    bold_family.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
}

/// Every colour the app draws with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Dialogs, the toolbar and the status bar.
    pub bg: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub disabled: Color32,
    pub placeholder: Color32,
    pub field: Color32,
    pub field_off: Color32,
    pub field_edge: Color32,
    pub readonly: Color32,
    pub border: Color32,
    pub border_soft: Color32,
    pub check_edge: Color32,
    pub arrow: Color32,
    pub accent: Color32,
    pub accent_hot: Color32,
    pub accent_down: Color32,
    pub accent_edge: Color32,
    /// Text on an accent-coloured face.
    pub on_accent: Color32,
    pub hover: Color32,
    pub hover_strong: Color32,
    pub select: Color32,
    pub button: Color32,
    pub button_edge: Color32,
    pub error: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub status: Color32,
    pub link: Color32,
    pub link_hot: Color32,
    /// A progress bar's empty part, and its filled part (top to bottom).
    pub track: Color32,
    pub bar_top: Color32,
    pub bar_bottom: Color32,
    /// The download list, every other row, the column header (top to bottom).
    pub list: Color32,
    pub list_alt: Color32,
    pub header_top: Color32,
    pub header_bottom: Color32,
    pub sidebar: Color32,
    pub picture: Color32,
}

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const THEMES: [&str; 9] = ["Light", "Dark", "Monochrome", "Neon", "Inverse", "Ocean", "Forest", "Sunset", "Follow Windows"];

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: c(0xf0f0f0),
    text: c(0x1a1a1a),
    muted: c(0x636363),
    disabled: c(0xa0a0a0),
    placeholder: c(0x747474),
    field: c(0xffffff),
    field_off: c(0xf4f4f4),
    field_edge: c(0x828790),
    readonly: c(0xfafafa),
    border: c(0xc8c8c8),
    border_soft: c(0xd8d8d8),
    check_edge: c(0x808080),
    arrow: c(0x404040),
    accent: c(0x0078d4),
    accent_hot: c(0x1779c3),
    accent_down: c(0x006cbe),
    accent_edge: c(0x005a9e),
    on_accent: c(0xffffff),
    hover: c(0xe5f3ff),
    hover_strong: c(0xcce8ff),
    select: c(0xcce4f7),
    button: c(0xfdfdfd),
    button_edge: c(0xc0c0c0),
    error: c(0xbc291b),
    success: c(0x0e720e),
    warn: c(0xe0a000),
    status: c(0x0000ff),
    link: c(0x0066cc),
    link_hot: c(0x004e8c),
    track: c(0xe6e6e6),
    bar_top: c(0x269bf0),
    bar_bottom: c(0x006cc8),
    list: c(0xffffff),
    list_alt: c(0xfafbfd),
    header_top: c(0xffffff),
    header_bottom: c(0xf3f3f3),
    sidebar: c(0xf7f9fc),
    picture: c(0xeef1f5),
};

pub const DARK: Palette = Palette {
    dark: true,
    bg: c(0x202020),
    text: c(0xe8e8e8),
    muted: c(0xa0a0a0),
    disabled: c(0x6a6a6a),
    placeholder: c(0x929292),
    field: c(0x2b2b2b),
    field_off: c(0x262626),
    field_edge: c(0x5a5a5a),
    readonly: c(0x272727),
    border: c(0x3c3c3c),
    border_soft: c(0x333333),
    check_edge: c(0x8a8a8a),
    arrow: c(0xc0c0c0),
    accent: c(0x2f70b9),
    accent_hot: c(0x4378b2),
    accent_down: c(0x2a78d0),
    accent_edge: c(0x2a6ea8),
    on_accent: c(0xffffff),
    hover: c(0x2d3a46),
    hover_strong: c(0x34506a),
    select: c(0x19344f),
    button: c(0x2d2d2d),
    button_edge: c(0x4a4a4a),
    error: c(0xff6b5b),
    success: c(0x5cd65c),
    warn: c(0xe0b030),
    status: c(0x6cb6ff),
    link: c(0x6cb6ff),
    link_hot: c(0x99ccff),
    track: c(0x3a3a3a),
    bar_top: c(0x3aa0f5),
    bar_bottom: c(0x1a76d0),
    list: c(0x1b1b1b),
    list_alt: c(0x1f1f1f),
    header_top: c(0x2a2a2a),
    header_bottom: c(0x242424),
    sidebar: c(0x1e1f22),
    picture: c(0x2a2d31),
};

pub const MONOCHROME: Palette = Palette {
    accent: c(0x333333),
    accent_hot: c(0x4a4a4a),
    accent_down: c(0x1f1f1f),
    accent_edge: c(0x111111),
    hover: c(0xededed),
    hover_strong: c(0xdddddd),
    select: c(0xd4d4d4),
    error: c(0x000000),
    success: c(0x3a3a3a),
    warn: c(0x777777),
    status: c(0x222222),
    link: c(0x111111),
    link_hot: c(0x555555),
    bar_top: c(0x666666),
    bar_bottom: c(0x222222),
    sidebar: c(0xf5f5f5),
    picture: c(0xeeeeee),
    list_alt: c(0xfafafa),
    muted: c(0x5b5b5b),
    ..LIGHT
};

pub const NEON: Palette = Palette {
    dark: true,
    bg: c(0x0d0d14),
    text: c(0xe6fbff),
    muted: c(0x8aa0b8),
    disabled: c(0x4a5568),
    placeholder: c(0x738093),
    field: c(0x141420),
    field_off: c(0x10101a),
    field_edge: c(0x3a2c6a),
    readonly: c(0x12121c),
    border: c(0x2c2c48),
    border_soft: c(0x22223a),
    check_edge: c(0x00e5ff),
    arrow: c(0x00e5ff),
    accent: c(0x00e5ff),
    accent_hot: c(0x5cf0ff),
    accent_down: c(0x00b8cc),
    accent_edge: c(0xff2bd6),
    on_accent: c(0x0d0d14),
    hover: c(0x1c1530),
    hover_strong: c(0x2a1a45),
    select: c(0x380f48),
    button: c(0x161624),
    button_edge: c(0x3a2c5a),
    error: c(0xff3b6b),
    success: c(0x39ff88),
    warn: c(0xffd60a),
    status: c(0x00e5ff),
    link: c(0xff4fd8),
    link_hot: c(0xff8ae6),
    track: c(0x1f1f33),
    bar_top: c(0xff2bd6),
    bar_bottom: c(0x7a00ff),
    list: c(0x0a0a10),
    list_alt: c(0x0f0f18),
    header_top: c(0x15152a),
    header_bottom: c(0x101020),
    sidebar: c(0x0f0f1a),
    picture: c(0x15152a),
};

pub const INVERSE: Palette = Palette {
    dark: true,
    bg: c(0x000000),
    text: c(0xffffff),
    muted: c(0xcccccc),
    disabled: c(0x808080),
    placeholder: c(0x9a9a9a),
    field: c(0x000000),
    field_off: c(0x111111),
    field_edge: c(0xffffff),
    readonly: c(0x0a0a0a),
    border: c(0xbdbdbd),
    border_soft: c(0x7a7a7a),
    check_edge: c(0xffffff),
    arrow: c(0xffffff),
    accent: c(0xffff00),
    accent_hot: c(0xffff66),
    accent_down: c(0xd6d600),
    accent_edge: c(0xffffff),
    on_accent: c(0x000000),
    hover: c(0x262600),
    hover_strong: c(0x3a3a00),
    select: c(0x2c2c00),
    button: c(0x000000),
    button_edge: c(0xffffff),
    error: c(0xff5555),
    success: c(0x00ff66),
    warn: c(0xffcc00),
    status: c(0x00ffff),
    link: c(0x00ffff),
    link_hot: c(0x99ffff),
    track: c(0x262626),
    bar_top: c(0xffff00),
    bar_bottom: c(0xd0d000),
    list: c(0x000000),
    list_alt: c(0x0a0a0a),
    header_top: c(0x141414),
    header_bottom: c(0x000000),
    sidebar: c(0x000000),
    picture: c(0x141414),
};

pub const OCEAN: Palette = Palette {
    bg: c(0xe6f0f7),
    text: c(0x0b2540),
    muted: c(0x435b71),
    field_edge: c(0x7c9bb8),
    readonly: c(0xf6fafd),
    border: c(0xb4cbdd),
    border_soft: c(0xc8dae8),
    accent: c(0x0077b6),
    accent_hot: c(0x147cb5),
    accent_down: c(0x00669c),
    accent_edge: c(0x005a8c),
    hover: c(0xd6ebf8),
    hover_strong: c(0xb9ddf3),
    select: c(0xa9d6f5),
    button: c(0xf5faff),
    button_edge: c(0x9fbfd8),
    status: c(0x0067a3),
    link: c(0x0067a3),
    link_hot: c(0x004a75),
    track: c(0xd7e4ee),
    bar_top: c(0x48cae4),
    bar_bottom: c(0x0077b6),
    list: c(0xfbfdff),
    list_alt: c(0xf1f7fc),
    header_top: c(0xf5faff),
    header_bottom: c(0xe3eef7),
    sidebar: c(0xdcebf6),
    picture: c(0xdbe9f4),
    error: c(0xa92518),
    success: c(0x0d670d),
    ..LIGHT
};

pub const FOREST: Palette = Palette {
    bg: c(0xe9f0e6),
    text: c(0x1c2b1a),
    muted: c(0x4e5d4a),
    field_edge: c(0x86a07d),
    readonly: c(0xf7faf6),
    border: c(0xbccdb5),
    border_soft: c(0xcfdcc9),
    accent: c(0x2e7d32),
    accent_hot: c(0x39853c),
    accent_down: c(0x256b29),
    accent_edge: c(0x1f5b22),
    hover: c(0xdcebd6),
    hover_strong: c(0xc5e1bd),
    select: c(0xb7dbad),
    button: c(0xf7fbf5),
    button_edge: c(0xa5bf9c),
    status: c(0x2d7a31),
    link: c(0x2d7a31),
    link_hot: c(0x1b5e20),
    track: c(0xdbe5d7),
    bar_top: c(0x66bb6a),
    bar_bottom: c(0x2e7d32),
    list: c(0xfcfefb),
    list_alt: c(0xf3f8f1),
    header_top: c(0xf7fbf5),
    header_bottom: c(0xe6efe2),
    sidebar: c(0xe0ebdb),
    picture: c(0xdfe9da),
    error: c(0xab2519),
    success: c(0x0d680d),
    ..LIGHT
};

pub const SUNSET: Palette = Palette {
    bg: c(0xfbeee4),
    text: c(0x3a1f14),
    muted: c(0x715042),
    field_edge: c(0xc79a85),
    readonly: c(0xfffaf7),
    border: c(0xe5c6b6),
    border_soft: c(0xefd8cb),
    accent: c(0xbe490a),
    accent_hot: c(0xc05519),
    accent_down: c(0xcc4c08),
    accent_edge: c(0xb54306),
    hover: c(0xfde3d2),
    hover_strong: c(0xfbcfb2),
    select: c(0xf9c4a3),
    button: c(0xfffaf6),
    button_edge: c(0xe0b8a4),
    status: c(0xc2410c),
    link: c(0xc2410c),
    link_hot: c(0x9a3412),
    track: c(0xf3e1d6),
    bar_top: c(0xffa94d),
    bar_bottom: c(0xe8590c),
    list: c(0xfffcfa),
    list_alt: c(0xfdf4ee),
    header_top: c(0xfffaf6),
    header_bottom: c(0xf8e7db),
    sidebar: c(0xf8e4d6),
    picture: c(0xf6e1d3),
    error: c(0xa72418),
    success: c(0x0c650c),
    ..LIGHT
};

impl Palette {
    /// Between two themes: `t` 0 is this one, 1 is `to`.
    fn toward(&self, to: &Palette, t: f32) -> Palette {
        let m = |a, b| crate::motion::mix(a, b, t);
        Palette {
            dark: to.dark,
            bg: m(self.bg, to.bg),
            text: m(self.text, to.text),
            muted: m(self.muted, to.muted),
            disabled: m(self.disabled, to.disabled),
            placeholder: m(self.placeholder, to.placeholder),
            field: m(self.field, to.field),
            field_off: m(self.field_off, to.field_off),
            field_edge: m(self.field_edge, to.field_edge),
            readonly: m(self.readonly, to.readonly),
            border: m(self.border, to.border),
            border_soft: m(self.border_soft, to.border_soft),
            check_edge: m(self.check_edge, to.check_edge),
            arrow: m(self.arrow, to.arrow),
            accent: m(self.accent, to.accent),
            accent_hot: m(self.accent_hot, to.accent_hot),
            accent_down: m(self.accent_down, to.accent_down),
            accent_edge: m(self.accent_edge, to.accent_edge),
            on_accent: m(self.on_accent, to.on_accent),
            hover: m(self.hover, to.hover),
            hover_strong: m(self.hover_strong, to.hover_strong),
            select: m(self.select, to.select),
            button: m(self.button, to.button),
            button_edge: m(self.button_edge, to.button_edge),
            error: m(self.error, to.error),
            success: m(self.success, to.success),
            warn: m(self.warn, to.warn),
            status: m(self.status, to.status),
            link: m(self.link, to.link),
            link_hot: m(self.link_hot, to.link_hot),
            track: m(self.track, to.track),
            bar_top: m(self.bar_top, to.bar_top),
            bar_bottom: m(self.bar_bottom, to.bar_bottom),
            list: m(self.list, to.list),
            list_alt: m(self.list_alt, to.list_alt),
            header_top: m(self.header_top, to.header_top),
            header_bottom: m(self.header_bottom, to.header_bottom),
            sidebar: m(self.sidebar, to.sidebar),
            picture: m(self.picture, to.picture),
        }
    }
}

/// How bright a colour looks (WCAG's relative luminance).
fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG's contrast of two colours, 1 to 21.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The ink, white or near black, that reads best on `face`.
pub fn ink_on(face: Color32) -> Color32 {
    let dark = c(0x111111);
    if contrast(face, Color32::WHITE) >= contrast(face, dark) { Color32::WHITE } else { dark }
}

/// A change of theme on its way: the colours it left, and when.
static CHANGE: RwLock<Option<(Palette, Palette, std::time::Instant)>> = RwLock::new(None);
const CHANGE_SECS: f32 = 0.2;

static CURRENT: RwLock<Palette> = RwLock::new(LIGHT);
static CHOSEN: RwLock<String> = RwLock::new(String::new());

/// The colours now.
pub fn pal() -> Palette {
    CURRENT.read().map(|p| *p).unwrap_or(LIGHT)
}

/// The colours a change of theme is going to (those of now when none is on its way).
pub fn target() -> Palette {
    CHANGE.read().ok().and_then(|c| c.map(|(_, to, _)| to)).unwrap_or_else(pal)
}

/// Windows' own choice for apps: true when it is dark.
pub fn windows_is_dark() -> bool {
    #[cfg(windows)]
    {
        crate::win::apps_use_dark_theme()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The palette of a theme's name ("Follow Windows" asks Windows).
pub fn palette_of(name: &str) -> Palette {
    match name {
        "Dark" => DARK,
        "Monochrome" => MONOCHROME,
        "Neon" => NEON,
        "Inverse" => INVERSE,
        "Ocean" => OCEAN,
        "Forest" => FOREST,
        "Sunset" => SUNSET,
        "Follow Windows" => {
            if windows_is_dark() {
                DARK
            } else {
                LIGHT
            }
        }
        _ => LIGHT,
    }
}

/// Use theme `name` from now on, in every window. A change fades from the old colours (no flash
/// from dark to light).
pub fn set(ctx: &egui::Context, name: &str) {
    let p = palette_of(name);
    let first = match CHOSEN.write() {
        Ok(mut c) => std::mem::replace(&mut *c, name.to_string()).is_empty(),
        Err(_) => true,
    };
    if !first {
        if pal() != p
            && let Ok(mut c) = CHANGE.write()
        {
            *c = Some((pal(), p, std::time::Instant::now()));
        }
        ctx.request_repaint();
        return;
    }
    if let Ok(mut c) = CURRENT.write() {
        *c = p;
    }
    style(ctx, &p);
    ctx.request_repaint();
}

/// Once a frame: a change of theme goes on.
pub fn tick(ctx: &egui::Context) {
    let Some((from, to, at)) = CHANGE.read().ok().and_then(|c| *c) else { return };
    let t = at.elapsed().as_secs_f32() / CHANGE_SECS;
    let p = if t >= 1.0 { to } else { from.toward(&to, crate::motion::Curve::Ease.at(t)) };
    if let Ok(mut c) = CURRENT.write() {
        *c = p;
    }
    style(ctx, &p);
    if t >= 1.0 {
        if let Ok(mut c) = CHANGE.write() {
            *c = None;
        }
        ctx.request_repaint();
    } else {
        crate::motion::next_frame(ctx);
    }
}

/// "Follow Windows": a change of Windows' light/dark setting is followed (checked now and then).
pub fn follow_windows(ctx: &egui::Context) {
    let chosen = CHOSEN.read().map(|c| c.clone()).unwrap_or_default();
    if chosen != "Follow Windows" {
        return;
    }
    let key = egui::Id::new("theme-follow-checked");
    let now = ctx.input(|i| i.time);
    let last = ctx.data(|d| d.get_temp::<f64>(key)).unwrap_or(-10.0);
    if now - last < 3.0 {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, now));
    if CHANGE.read().is_ok_and(|c| c.is_none()) && palette_of(&chosen) != pal() {
        set(ctx, &chosen);
    }
}

/// The window's own title bar dark or light with the theme (each window once per change).
pub fn title_bar(ctx: &egui::Context) {
    let dark = pal().dark;
    let key = egui::Id::new(("theme-title-bar", ctx.viewport_id()));
    if ctx.data(|d| d.get_temp::<bool>(key)) != Some(dark) {
        ctx.data_mut(|d| d.insert_temp(key, dark));
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark { egui::SystemTheme::Dark } else { egui::SystemTheme::Light }));
    }
}

fn style(ctx: &egui::Context, p: &Palette) {
    let mut style = (*ctx.style()).clone();
    use egui::{FontId, TextStyle};
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(12.5)),
        (TextStyle::Button, FontId::proportional(12.5)),
        (TextStyle::Heading, FontId::new(16.0, FontFamily::Name("bold".into()))),
        (TextStyle::Monospace, FontId::monospace(12.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.menu_margin = egui::Margin::same(4);
    // A tooltip waits; the next one along the toolbar comes at once.
    style.interaction.tooltip_delay = 0.5;
    style.interaction.tooltip_grace_time = 0.4;
    // Scroll bars stay thin and pale until the pointer is on them.
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 8.0,
        floating_width: 4.0,
        dormant_handle_opacity: 0.25,
        active_handle_opacity: 0.35,
        interact_handle_opacity: 0.55,
        interact_background_opacity: 0.0,
        ..egui::style::ScrollStyle::floating()
    };
    // Menus and tooltips fade in.
    style.animation_time = 0.125;
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.field;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.list_alt;
    v.code_bg_color = p.readonly;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.link;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.error;
    v.text_cursor.stroke = Stroke::new(1.5_f32, p.text);
    v.selection.bg_fill = p.select;
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.noninteractive.bg_fill = p.bg;
    v.widgets.noninteractive.weak_bg_fill = p.bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_soft);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.weak_bg_fill = p.button;
    v.widgets.inactive.bg_fill = p.button;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.button_edge);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.hover_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.active.weak_bg_fill = p.hover_strong;
    v.widgets.active.bg_fill = p.hover_strong;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.open.weak_bg_fill = p.hover;
    v.widgets.open.bg_fill = p.hover;
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = crate::winui::CONTROL;
        w.expansion = 0.0;
    }
    v.menu_corner_radius = crate::winui::PANEL;
    v.window_corner_radius = crate::winui::PANEL;
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if p.dark { 120 } else { 36 }) };
    style.visuals = v;
    ctx.set_style(style);
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_theme_has_readable_text() {
        let lum = |c: egui::Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
        for name in super::THEMES {
            let p = super::palette_of(name);
            for (what, back) in [("bg", p.bg), ("list", p.list), ("field", p.field), ("select", p.select)] {
                let d = (lum(p.text) - lum(back)).abs();
                assert!(d > 100.0, "{name}: text on {what} too faint ({d})");
            }
            assert!((lum(p.on_accent) - lum(p.accent)).abs() > 60.0, "{name}: text on the accent too faint");
            assert_eq!(p.dark, lum(p.bg) < 128.0, "{name}: dark flag");
        }
    }

    /// WCAG AA: 4.5 for text. Everything the windows write, on everything they write it on.
    #[test]
    fn every_theme_reads_well() {
        let mut bad = Vec::new();
        for name in super::THEMES {
            let p = super::palette_of(name);
            let backs = [("bg", p.bg), ("list", p.list), ("list_alt", p.list_alt), ("field", p.field)];
            for (what, ink) in [("text", p.text), ("muted", p.muted), ("error", p.error), ("success", p.success), ("status", p.status), ("link", p.link)] {
                for (on, back) in backs {
                    let k = super::contrast(ink, back);
                    if k < 4.5 {
                        bad.push(format!("{name}: {what} on {on} {k:.2}"));
                    }
                }
            }
            for (what, ink) in [("error", p.error), ("success", p.success), ("muted", p.muted)] {
                let k = super::contrast(ink, p.select);
                if k < 4.5 {
                    bad.push(format!("{name}: {what} on select {k:.2}"));
                }
            }
            for (what, face) in [("accent", p.accent), ("accent_hot", p.accent_hot)] {
                let k = super::contrast(p.on_accent, face);
                if k < 4.5 {
                    bad.push(format!("{name}: on_accent on {what} {k:.2}"));
                }
            }
            let k = super::contrast(p.placeholder, p.field);
            if k < 4.5 {
                bad.push(format!("{name}: placeholder {k:.2}"));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }

    #[test]
    fn a_change_of_theme_ends_at_the_new_colours() {
        assert_eq!(super::LIGHT.toward(&super::DARK, 1.0), super::DARK);
        let half = super::LIGHT.toward(&super::DARK, 0.5);
        assert!(half.bg.r() < super::LIGHT.bg.r() && half.bg.r() > super::DARK.bg.r());
    }
}
