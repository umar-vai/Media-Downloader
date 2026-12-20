//! Properties: a download's address, folder, and its name (renamed here).

use crate::dialogs::{self, Outcome};
use crate::model::List;
use crate::util;
use crate::winui::{self, ButtonKind, r};

pub struct Properties {
    id: u64,
    name: String,
}

const W: f32 = 520.0;
const H: f32 = 250.0;

impl Properties {
    pub fn new(id: u64, list: &List) -> Self {
        Properties { id, name: list.get(id).map(|i| i.name.clone()).unwrap_or_default() }
    }

    pub fn show(&mut self, ctx: &egui::Context, list: &List) -> Outcome<(u64, String)> {
        let Some(item) = list.get(self.id).cloned() else { return Outcome::Closed };
        dialogs::window(ctx, "properties", "Properties", [W, H], false, winui::BG(), |ui, o| {
            let p = ui.painter().clone();
            let rows = [
                ("Address", item.url.clone()),
                ("Page", item.page_url.clone()),
                ("Folder", item.folder.display().to_string()),
                ("Size", item.size.map(util::size).unwrap_or_default()),
                ("Added", util::date(item.added)),
            ];
            let mut y = 20.0;
            winui::text(&p, o.x + 14.0, o.y + y + 4.0, "File name", winui::MUTED());
            winui::text_field(ui, r(o, 100.0, y - 8.0, W - 114.0, 24.0), &mut self.name, "prop-name", true);
            y += 32.0;
            for (label, value) in rows {
                winui::text(&p, o.x + 14.0, o.y + y + 4.0, label, winui::MUTED());
                winui::readonly_field(ui, r(o, 100.0, y - 8.0, W - 114.0, 22.0), &value, ("prop", label));
                y += 28.0;
            }
            let ok = winui::button(ui, r(o, W - 196.0, H - 38.0, 88.0, 28.0), "OK", ButtonKind::Default, false, None);
            let cancel = winui::button(ui, r(o, W - 100.0, H - 38.0, 88.0, 28.0), "Cancel", ButtonKind::Normal, false, None);
            if cancel.clicked() || winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if ok.clicked() || winui::enter_pressed(ui) {
                return Outcome::Done((self.id, self.name.clone()));
            }
            Outcome::Open
        })
    }
}
