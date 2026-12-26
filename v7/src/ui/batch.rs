//! Batch download: many links at once (up to 300), each a download of its own.

use crate::dialogs::{self, Outcome};
use crate::settings::{QUALITIES, Settings};
use crate::winui::{self, ButtonKind, r};

pub struct Picked {
    pub links: Vec<String>,
    pub mode: String,
    pub quality: String,
    pub later: bool,
}

pub struct Batch {
    text: String,
    mode: String,
    quality: String,
    status: String,
}

const W: f32 = 560.0;
const H: f32 = 400.0;

/// A word without the punctuation around it. A closing bracket that was opened inside the link
/// is the link's own: ".../Foo_(bar)".
fn bare_link(word: &str) -> &str {
    let mut w = word.trim_start_matches([',', ';', '(', ')']);
    loop {
        let shorter = w.trim_end_matches([',', ';', '(']);
        let extra = shorter.ends_with(')') && shorter.matches(')').count() > shorter.matches('(').count();
        let shorter = if extra { &shorter[..shorter.len() - 1] } else { shorter };
        if shorter.len() == w.len() {
            return w;
        }
        w = shorter;
    }
}

pub fn links_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '<' || c == '>') {
        let w = bare_link(word);
        if (w.starts_with("http://") || w.starts_with("https://")) && !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    }
    out.truncate(300);
    out
}

impl Batch {
    pub fn new(s: &Settings) -> Self {
        let clip = {
            #[cfg(windows)]
            {
                crate::win::clipboard_text().unwrap_or_default()
            }
            #[cfg(not(windows))]
            {
                String::new()
            }
        };
        let found = links_in(&clip);
        Batch { text: found.join("\n"), mode: s.default_mode.clone(), quality: s.video_quality.clone(), status: String::new() }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Picked> {
        dialogs::window(ctx, "batch", "Batch download", [W, H], true, winui::BG(), |ui, o| {
            let p = ui.painter().clone();
            winui::text(&p, o.x + 14.0, o.y + 24.0, "Paste links, one per line (or any text with links in it):", winui::TEXT());
            winui::text_area(ui, r(o, 14.0, 34.0, W - 28.0, 250.0), &mut self.text, "batch-text");
            let n = links_in(&self.text).len();
            winui::text(&p, o.x + 14.0, o.y + 304.0, &crate::util::count(n, "link"), winui::MUTED());
            if winui::radio(ui, o + egui::vec2(100.0, 295.5), self.mode == "Video", "Video", true) {
                self.mode = "Video".into();
            }
            if winui::radio(ui, o + egui::vec2(170.0, 295.5), self.mode == "Audio", "Audio only", true) {
                self.mode = "Audio".into();
            }
            let at = QUALITIES.iter().position(|q| *q == self.quality).unwrap_or(0);
            winui::text(&p, o.x + 300.0, o.y + 304.0, "Quality", winui::label_color(self.mode == "Video"));
            if let Some(i) = winui::combo_light(ui, r(o, 350.0, 290.0, 130.0, 24.0), &QUALITIES, at, self.mode == "Video", "batch-q") {
                self.quality = QUALITIES[i].to_string();
            }
            if !self.status.is_empty() {
                winui::text(&p, o.x + 14.0, o.y + H - 50.0, &self.status, winui::ERROR());
            }
            let start = winui::button(ui, r(o, W - 330.0, H - 40.0, 110.0, 28.0), "Download all", ButtonKind::Accent, false, None);
            let later = winui::button(ui, r(o, W - 212.0, H - 40.0, 110.0, 28.0), "Add, start later", ButtonKind::Normal, false, None);
            let cancel = winui::button(ui, r(o, W - 94.0, H - 40.0, 80.0, 28.0), "Cancel", ButtonKind::Normal, false, None);
            if cancel.clicked() || winui::escape_pressed(ui) {
                return Outcome::Closed;
            }
            if start.clicked() || later.clicked() {
                let links = links_in(&self.text);
                if links.is_empty() {
                    self.status = "No links found.".into();
                    return Outcome::Open;
                }
                return Outcome::Done(Picked { links, mode: self.mode.clone(), quality: self.quality.clone(), later: later.clicked() });
            }
            Outcome::Open
        })
    }
}

#[cfg(test)]
mod tests {
    use super::links_in;

    #[test]
    fn a_bracket_that_belongs_to_the_link_stays() {
        let one = |text: &str, link: &str| assert_eq!(links_in(text), [link], "{text}");
        let wiki = "https://h.com/wiki/Foo_(bar)";
        one(wiki, wiki);
        one("https://h.com/Foo_(bar), next", wiki.replace("wiki/", "").as_str());
        // Around the link: not a part of it.
        one("(see https://h.com/wiki/Foo_(bar))", wiki);
        one("(https://h.com/wiki/Foo_(bar)),", wiki);
        one("(https://h.com/a.zip)", "https://h.com/a.zip");
        one("(https://h.com/a.zip);", "https://h.com/a.zip");
        one("https://h.com/a_(1)_(2)", "https://h.com/a_(1)_(2)");
        one("https://h.com/a_(1).zip", "https://h.com/a_(1).zip");
        one("https://h.com/বই_(১)", "https://h.com/বই_(১)");
        assert!(links_in("() ) ( ,;").is_empty());
    }

    #[test]
    fn links_are_found_in_text() {
        let l = links_in("see https://a.com/x.zip, and (https://b.com/y) https://a.com/x.zip\nftp://no");
        assert_eq!(l, vec!["https://a.com/x.zip", "https://b.com/y"]);
    }
}
