//! Questions: delete (with the files?), download again?, quit while downloading?

use crate::app::NewDownload;
use crate::dialogs::{self, Outcome};
use crate::winui::{self, ButtonKind, r};

pub enum Kind {
    Redownload { nd: Box<NewDownload>, existing: u64 },
    Delete { ids: Vec<u64> },
    Quit,
    Info,
}

pub struct Ask {
    pub kind: Kind,
    title: String,
    text: String,
    buttons: Vec<&'static str>,
    key: String,
}

impl Ask {
    fn new(kind: Kind, title: &str, text: String, buttons: Vec<&'static str>) -> Self {
        Ask { kind, title: title.into(), text, buttons, key: format!("ask-{}", crate::util::random_hex(4)) }
    }

    pub fn redownload(nd: NewDownload, existing: u64) -> Self {
        let name = nd.name.clone();
        Ask::new(
            Kind::Redownload { nd: Box::new(nd), existing },
            "Already downloaded",
            format!("\"{name}\" was downloaded before.\nDownload it again?"),
            vec!["Download again", "Open the file", "Cancel"],
        )
    }

    pub fn delete(ids: Vec<u64>, any_done: bool) -> Self {
        let n = ids.len();
        let what = if n == 1 { "this download".to_string() } else { format!("these {n} downloads") };
        let buttons = if any_done { vec!["Remove from list", "Delete the files too", "Cancel"] } else { vec!["Delete", "Cancel"] };
        let mut a = Ask::new(Kind::Delete { ids }, "Delete", format!("Delete {what} from the list?"), buttons);
        if !any_done {
            a.buttons = vec!["Delete", "Cancel"];
        }
        a
    }

    pub fn quit(running: usize) -> Self {
        let text = if running > 0 {
            format!(
                "{} running. {} now and can be resumed when you start the app again.\nExit Media Downloader?",
                if running == 1 { "1 download is".to_string() } else { format!("{running} downloads are") },
                if running == 1 { "It stops" } else { "They stop" }
            )
        } else {
            "Exit Media Downloader?".into()
        };
        Ask::new(Kind::Quit, "Exit", text, vec!["Exit", "Cancel"])
    }

    pub fn is_quit(&self) -> bool {
        matches!(self.kind, Kind::Quit)
    }

    /// The button pressed (its index), or Closed.
    pub fn show(&mut self, ctx: &egui::Context, nth: usize) -> Outcome<usize> {
        let w = 440.0;
        let h = 150.0;
        let (title, text, buttons, key) = (self.title.clone(), self.text.clone(), self.buttons.clone(), self.key.clone());
        let delete_two = matches!(self.kind, Kind::Delete { .. }) && buttons.len() == 2;
        dialogs::window_ex(ctx, &key, &title, [w, h], false, winui::BG(), nth, true, |ui, o| {
            let p = ui.painter().clone();
            let mut y = 30.0;
            for line in text.lines() {
                winui::fit(ui, &p, o.x + 20.0, o.y + y, line, winui::TEXT(), o.x + w - 20.0, (&key, line));
                y += 18.0;
            }
            let bw = 130.0;
            let mut x = w - 12.0 - buttons.len() as f32 * (bw + 8.0) + 8.0;
            let mut chosen = None;
            for (i, b) in buttons.iter().enumerate() {
                let kind = if i == 0 { ButtonKind::Default } else { ButtonKind::Normal };
                if winui::button(ui, r(o, x, h - 40.0, bw, 28.0), b, kind, false, None).clicked() {
                    chosen = Some(i);
                }
                x += bw + 8.0;
            }
            if winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if winui::enter_pressed(ui) {
                chosen = Some(0);
            }
            match chosen {
                // "Delete" alone (no finished file among them) is "remove from list".
                Some(i) if i == buttons.len() - 1 && buttons[i] == "Cancel" => Outcome::Closed,
                Some(i) if delete_two => Outcome::Done(i),
                Some(i) => Outcome::Done(i),
                None => Outcome::Open,
            }
        })
    }
}
