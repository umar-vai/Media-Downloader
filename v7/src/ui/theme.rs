//! The look: Windows' own font (Segoe UI, with Bangla, Hindi, Arabic, Chinese... from the
//! system's fonts), light grey windows, white list, blue selection, as IDM.

use egui::{Color32, FontData, FontDefinitions, FontFamily, Stroke};

fn system_font(names: &[&str]) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

pub fn apply(ctx: &egui::Context) {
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
    style.interaction.tooltip_delay = 0.5;
    let mut v = egui::Visuals::light();
    v.panel_fill = Color32::from_rgb(0xf0, 0xf0, 0xf0);
    v.window_fill = Color32::WHITE;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = Color32::from_rgb(0xf7, 0xf9, 0xfc);
    v.override_text_color = Some(Color32::from_rgb(0x1a, 0x1a, 0x1a));
    v.selection.bg_fill = Color32::from_rgb(0xcc, 0xe4, 0xf7);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x00, 0x78, 0xd4));
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xe5, 0xf3, 0xff);
    v.widgets.hovered.bg_fill = Color32::from_rgb(0xe5, 0xf3, 0xff);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0xcc, 0xe8, 0xff));
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0xcc, 0xe8, 0xff);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xfd, 0xfd, 0xfd);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(0xc8));
    v.menu_corner_radius = egui::CornerRadius::same(4);
    v.window_corner_radius = egui::CornerRadius::same(6);
    v.popup_shadow = egui::epaint::Shadow { offset: [2, 3], blur: 8, spread: 0, color: Color32::from_black_alpha(40) };
    style.visuals = v;
    ctx.set_style(style);
}
