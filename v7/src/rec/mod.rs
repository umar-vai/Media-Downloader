//! Media Downloader's own recorders, written in Rust (version 6 had them in Python).

pub mod audio;

pub mod audiowin;
#[allow(unsafe_code)] // the screens' list (EnumDisplayMonitors)
pub mod screen;
#[allow(unsafe_code)] // the area picker's own Win32 window
pub mod pick;
#[allow(unsafe_code)] // the recording area's frame, a Win32 window of its own
pub mod frame;
pub mod screenwin;
pub mod editor;
pub mod editorwin;
pub mod timeline;
pub mod player;

/// A drop-down list for the recorders' and the editor's windows: the whole box opens its list
/// (`winui::combo_light`), showing `shown`; the index in `items` chosen this frame.
pub fn dropdown(
    ui: &mut egui::Ui,
    id: &str,
    rc: egui::Rect,
    shown: &str,
    items: &[String],
    enabled: bool,
) -> Option<usize> {
    match items.iter().position(|s| s == shown) {
        Some(at) => {
            let list: Vec<&str> = items.iter().map(String::as_str).collect();
            crate::winui::combo_light(ui, rc, &list, at, enabled, id)
        }
        // A value not in the list (a device unplugged since): shown first, never chosen.
        None => {
            let list: Vec<&str> = std::iter::once(shown)
                .chain(items.iter().map(String::as_str))
                .collect();
            crate::winui::combo_light(ui, rc, &list, 0, enabled, id)
                .and_then(|i| i.checked_sub(1))
        }
    }
}

/// Beside the time: red while recording, hollow while paused, none before. It doesn't blink: the
/// time running beside it says enough.
pub fn record_dot(p: &egui::Painter, at: egui::Pos2, recording: Option<bool>) {
    match recording {
        Some(true) => {
            p.circle_filled(at, 4.5, crate::winui::ERROR());
        }
        Some(false) => {
            p.circle_stroke(at, 4.0, egui::Stroke::new(1.5_f32, crate::winui::MUTED()));
        }
        None => {}
    }
}
