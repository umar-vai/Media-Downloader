//! The preview pane, as version 7's: beside the list, the selected download's picture (the one
//! Explorer shows for its file: a video's frame, a photo, a PDF's page; before the file is here,
//! the video's picture from its site; else its type's icon), then what is known of it. Several
//! selected: how many and their size. Shown and hidden with View → Preview pane or Alt+P.
//!
//! Pictures are made on threads of their own and kept by file, size and date: the window draws
//! what it has meanwhile and never waits for the disk or the network.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::icons::Icon;
use crate::model::{Item, Kind, Status};
use crate::motion;
use crate::util;
use crate::winui;

/// A picture: from a file on disk, or from a web address.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    File(PathBuf, u64),
    Web(String),
}

enum Pic {
    Making,
    Ready(egui::ColorImage, bool),
    Texture(egui::TextureHandle, bool),
    None,
}

static PICS: LazyLock<Mutex<HashMap<Key, Pic>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

const PX: u32 = 360;

fn make(key: Key, ctx: egui::Context) {
    std::thread::spawn(move || {
        let made = match &key {
            #[cfg(windows)]
            Key::File(path, _) => crate::win::thumbnail(path, PX).map(|(w, h, rgba, icon)| {
                (egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba), icon)
            }),
            #[cfg(not(windows))]
            Key::File(..) => None,
            Key::Web(url) => web_picture(url).map(|i| (i, false)),
        };
        if let Ok(mut pics) = PICS.lock() {
            pics.insert(key, made.map_or(Pic::None, |(i, icon)| Pic::Ready(i, icon)));
        }
        ctx.request_repaint();
    });
}

fn web_picture(url: &str) -> Option<egui::ColorImage> {
    let resp = crate::engine::http::agent().get(url).set("User-Agent", crate::engine::BROWSER_UA).call().ok()?;
    let mut bytes = Vec::new();
    {
        use std::io::Read;
        resp.into_reader().take(8 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    }
    let img = image::load_from_memory(&bytes).ok()?.thumbnail(PX, PX).to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img.into_raw()))
}

/// The picture for `key` when it is made (asked for once).
fn picture(ctx: &egui::Context, key: Key) -> Option<(egui::TextureHandle, bool)> {
    let mut pics = PICS.lock().ok()?;
    match pics.get(&key) {
        None => {
            pics.insert(key.clone(), Pic::Making);
            drop(pics);
            make(key, ctx.clone());
            None
        }
        Some(Pic::Making) | Some(Pic::None) => None,
        Some(Pic::Texture(t, icon)) => Some((t.clone(), *icon)),
        Some(Pic::Ready(..)) => {
            let Some(Pic::Ready(img, icon)) = pics.remove(&key) else { return None };
            let tex = ctx.load_texture(format!("preview-{key:?}"), img, egui::TextureOptions::LINEAR);
            pics.insert(key, Pic::Texture(tex.clone(), icon));
            if pics.len() > 80 {
                // Old pictures go (a long list scrolled through).
                let k = pics.keys().next().cloned();
                if let Some(k) = k {
                    pics.remove(&k);
                }
            }
            Some((tex, icon))
        }
    }
}

/// The pane, in `ui` (a side panel).
pub fn show(ui: &mut Ui, selected: &[Item], live_speed: Option<f64>) {
    let rc = ui.max_rect();
    let x0 = rc.min.x + 12.0;
    let x1 = rc.max.x - 12.0;
    let p = ui.painter().clone();
    match selected {
        [] => {
            Icon::Video.image(true).paint_at(ui, Rect::from_center_size(pos2(rc.center().x, rc.min.y + 80.0), vec2(48.0, 48.0)));
            let mut y = rc.min.y + 130.0;
            for line in ["Select a download to see", "its picture and details here."] {
                p.text(pos2(rc.center().x, y), Align2::CENTER_CENTER, line, winui::font(), winui::MUTED());
                y += 18.0;
            }
        }
        [one] => one_item(ui, x0, x1, rc, one, live_speed),
        many => {
            let total: u64 = many.iter().map(|i| i.size.unwrap_or(i.downloaded)).sum();
            let done = many.iter().filter(|i| i.status == Status::Complete).count();
            let mut y = rc.min.y + 24.0;
            winui::text_bold(&p, x0, y, &format!("{} downloads selected", many.len()), winui::TEXT());
            y += 22.0;
            winui::text(&p, x0, y, &format!("Size together: {}", util::size(total)), winui::TEXT());
            y += 18.0;
            winui::text(&p, x0, y, &format!("Finished: {done}   Not finished: {}", many.len() - done), winui::MUTED());
        }
    }
}

fn one_item(ui: &mut Ui, x0: f32, x1: f32, rc: Rect, item: &Item, live_speed: Option<f64>) {
    let ctx = ui.ctx().clone();
    let path = item.path();
    let here = item.status == Status::Complete && path.is_file();
    // The picture: Explorer's for a finished file, the site's for a video on its way.
    let key = if here {
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Some(Key::File(path.clone(), len))
    } else if !item.thumbnail.is_empty() {
        Some(Key::Web(item.thumbnail.clone()))
    } else {
        None
    };
    let w = x1 - x0;
    let box_h = (w * 9.0 / 16.0).clamp(90.0, 240.0);
    let pic_rc = Rect::from_min_size(pos2(x0, rc.min.y + 12.0), vec2(w, box_h));
    let p = ui.painter().clone();
    p.rect_filled(pic_rc, winui::PANEL, winui::pal().picture);
    let shown = key.and_then(|k| picture(&ctx, k));
    match shown {
        Some((tex, icon)) => {
            let size = tex.size_vec2();
            let room = if icon { pic_rc.shrink(box_h * 0.25) } else { pic_rc.shrink(2.0) };
            let scale = (room.width() / size.x).min(room.height() / size.y).min(if icon { 1.5 } else { 4.0 });
            let at = Rect::from_center_size(room.center(), size * scale);
            // A picture just made fades in; one already seen is simply there.
            let k = motion::appear(&ctx, egui::Id::new(("pic-in", tex.id())), motion::APPEAR);
            egui::Image::new((tex.id(), size)).corner_radius(4).tint(Color32::WHITE.gamma_multiply(k)).paint_at(ui, at);
        }
        None => {
            let side = (box_h * 0.42).min(80.0);
            Icon::of_category(item.category()).image(true).paint_at(ui, Rect::from_center_size(pic_rc.center(), vec2(side, side)));
        }
    }
    p.rect_stroke(pic_rc, winui::PANEL, Stroke::new(1.0_f32, winui::pal().border_soft), StrokeKind::Inside);
    // A finished video or song: a click on the picture plays it.
    let resp = ui.interact(pic_rc, ui.id().with(("preview-pic", item.id)), if here { Sense::click() } else { Sense::hover() });
    if here && matches!(item.category(), util::Category::Video | util::Category::Music) {
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let c = pic_rc.center();
        let hot = motion::hover(&ctx, resp.id, resp.hovered());
        let size = motion::press(&ctx, resp.id, resp.is_pointer_button_down_on());
        motion::scaled(ui, c, size, |ui| {
            let p = ui.painter();
            p.circle_filled(c, 20.0, Color32::from_black_alpha((120.0 + 50.0 * hot) as u8));
            let tri = vec![pos2(c.x - 6.0, c.y - 10.0), pos2(c.x - 6.0, c.y + 10.0), pos2(c.x + 11.0, c.y)];
            p.add(egui::Shape::convex_polygon(tri, Color32::WHITE, Stroke::NONE));
        });
        winui::focus_ring(ui, &resp, pic_rc, winui::PANEL);
        if resp.clicked() {
            #[cfg(windows)]
            crate::win::open(&path);
        }
    } else if here && resp.double_clicked() {
        #[cfg(windows)]
        crate::win::open(&path);
    }

    // The name, on as many lines as it takes (three at most).
    let mut y = pic_rc.max.y + 12.0;
    let galley = p.layout(item.name.clone(), egui::FontId::new(13.0, egui::FontFamily::Name("bold".into())), winui::TEXT(), w);
    let rows = galley.rows.len();
    let gh = galley.rect.height();
    if rows <= 3 {
        p.galley(pos2(x0, y), galley, winui::TEXT());
        y += gh + 8.0;
    } else {
        let short = winui::shorten(&p, &item.name, w);
        winui::fit(ui, &p, x0, y + 12.0, &short, winui::TEXT(), x1, ("pv-name", item.id));
        y += 24.0;
    }

    let status = match item.status {
        Status::Complete => "Complete".to_string(),
        Status::Downloading => match (item.fraction(), live_speed) {
            (Some(f), Some(s)) => format!("Downloading {:.1}%  ·  {}", f * 100.0, util::rate(s)),
            (Some(f), None) => format!("Downloading {:.1}%", f * 100.0),
            _ => "Downloading".into(),
        },
        Status::Paused => match item.fraction() {
            Some(f) if f > 0.0 => format!("Stopped at {:.1}%", f * 100.0),
            _ => "Stopped".into(),
        },
        Status::Queued => "Waiting".into(),
        Status::Failed => format!("Error: {}", item.error),
    };
    let status_color = match item.status {
        Status::Complete => winui::SUCCESS(),
        Status::Failed => winui::ERROR(),
        Status::Downloading => winui::STATUS_BLUE(),
        _ => winui::TEXT(),
    };
    let kind = match item.kind {
        Kind::Video if item.mode == "Audio" => format!("Audio ({})", item.audio_format.to_uppercase()),
        Kind::Video | Kind::Hls | Kind::Pair => format!("Video{}", if item.quality.is_empty() || item.quality == "Best available" { String::new() } else { format!(", {}", item.quality) }),
        Kind::File => type_name(&item.name),
    };
    let size = match (item.size, item.status) {
        (Some(s), Status::Complete) => format!("{} ({} bytes)", util::size(s), util::integer(s)),
        (Some(s), _) => format!("{} of {}", util::size(item.downloaded), util::size(s)),
        (None, _) if item.downloaded > 0 => util::size(item.downloaded),
        _ => "Unknown".into(),
    };
    let saved = if item.status == Status::Complete && !here {
        format!("{} (the file isn't there now)", item.folder.display())
    } else {
        item.folder.display().to_string()
    };
    let mut rows: Vec<(&str, String, Color32)> = vec![
        ("Status", status, status_color),
        ("Type", kind, winui::TEXT()),
        ("Size", size, winui::TEXT()),
        ("Saved in", saved, if item.status == Status::Complete && !here { winui::ERROR() } else { winui::TEXT() }),
        ("Site", item.host(), winui::TEXT()),
        ("Address", item.url.clone(), winui::MUTED()),
    ];
    if !item.page_url.is_empty() && item.page_url != item.url {
        rows.push(("Page", item.page_url.clone(), winui::MUTED()));
    }
    rows.push(("Added", util::date(item.added), winui::TEXT()));
    if item.finished > 0 {
        rows.push(("Finished", util::date(item.finished), winui::TEXT()));
    }
    if item.active_ms > 0 && item.status == Status::Complete {
        let mut t = util::duration(item.active_ms as f64 / 1000.0);
        if let Some(a) = item.average_rate() {
            t.push_str(&format!(" at {}", util::rate(a)));
        }
        rows.push(("Took", t, winui::TEXT()));
    }
    let label_w = 64.0;
    for (label, value, color) in rows {
        if y > rc.max.y - 48.0 {
            break;
        }
        winui::text(&p, x0, y + 12.0, label, winui::MUTED());
        winui::fit(ui, &p, x0 + label_w, y + 12.0, &value, color, x1, ("pv", label, item.id));
        y += 20.0;
    }

    // Buttons at the bottom.
    let by = rc.max.y - 38.0;
    let bw = ((w - 8.0) / 2.0).min(120.0);
    if here {
        if winui::button(ui, Rect::from_min_size(pos2(x0, by), vec2(bw, 28.0)), "Open", winui::ButtonKind::Default, false, None).clicked() {
            #[cfg(windows)]
            crate::win::open(&path);
        }
    }
    if winui::button(ui, Rect::from_min_size(pos2(if here { x0 + bw + 8.0 } else { x0 }, by), vec2(bw, 28.0)), "Open folder", winui::ButtonKind::Normal, false, None).clicked() {
        #[cfg(windows)]
        crate::win::show_in_folder(&path);
    }
}

fn type_name(name: &str) -> String {
    let ext = util::ext_of(name);
    if ext.is_empty() {
        return "File".into();
    }
    let what = match util::Category::of(name) {
        util::Category::Video => "Video",
        util::Category::Music => "Audio",
        util::Category::Compressed => "Archive",
        util::Category::Documents => "Document",
        util::Category::Programs => "Program",
        util::Category::Other => "File",
    };
    format!("{what} ({})", ext.trim_start_matches('.').to_uppercase())
}

/// A picture from the web (a video's thumbnail), once it has come.
pub fn web(ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
    if url.is_empty() {
        return None;
    }
    picture(ctx, Key::Web(url.to_string())).map(|(t, _)| t)
}
