//! Version 7's gliding bar: the figures a download reports come a few times a second, and the
//! bar slides from where it is drawn to the new figure over about as long as the last step
//! took, so it moves smoothly instead of jumping.

const GLIDE_SLACK: f64 = 1.25;
const GLIDE_MIN: f64 = 0.05;
const GLIDE_MAX: f64 = 0.6;
const GLIDE_HOLD: f64 = 1.0;

#[derive(Clone, Debug, Default)]
pub struct Glide {
    seen: bool,
    at: f64,
    span: f64,
    from_done: f64,
    done: u64,
    from_parts: Vec<f64>,
    parts: Vec<(u64, u64)>,
}

pub struct Drawn {
    pub done: f64,
    /// Each part's start and how much of it is drawn done.
    pub parts: Vec<(u64, f64)>,
    /// Still moving: wants another frame.
    pub busy: bool,
}

impl Glide {
    fn part(&self, now: f64) -> f64 {
        if self.span <= 0.0 { 1.0 } else { ((now - self.at) / self.span).clamp(0.0, 1.0) }
    }

    /// The figures at `now`: `done` bytes, each part's (start, done). `jump`: drawn as they are.
    pub fn step(&mut self, now: f64, done: u64, parts: &[(u64, u64)], jump: bool) -> Drawn {
        if !self.seen || jump || done < self.done {
            self.seen = true;
            self.at = now;
            self.span = 0.0;
            self.from_done = done as f64;
            self.from_parts = parts.iter().map(|&(_, d)| d as f64).collect();
            self.done = done;
            self.parts = parts.to_vec();
        } else if done != self.done || parts != self.parts.as_slice() {
            let u = self.part(now);
            let at = |from: f64, to: u64| from + (to as f64 - from) * u;
            let drawn = at(self.from_done, self.done);
            let drawn_parts: Vec<(u64, f64)> = self
                .parts
                .iter()
                .zip(&self.from_parts)
                .map(|(&(start, d), &from)| (start, at(from, d)))
                .collect();
            // A new part (a connection took half of another) grows from nothing.
            self.from_parts = parts
                .iter()
                .map(|&(start, d)| drawn_parts.iter().find(|(s, _)| *s == start).map_or(0.0, |&(_, x)| x.min(d as f64)))
                .collect();
            self.from_done = drawn.min(done as f64);
            self.span = ((now - self.at) * GLIDE_SLACK).clamp(GLIDE_MIN, GLIDE_MAX);
            self.at = now;
            self.done = done;
            self.parts = parts.to_vec();
        }
        let u = self.part(now);
        let at = |from: f64, to: u64| from + (to as f64 - from) * u;
        Drawn {
            done: at(self.from_done, self.done),
            parts: self.parts.iter().zip(&self.from_parts).map(|(&(s, d), &from)| (s, at(from, d))).collect(),
            busy: u < 1.0 || now - self.at < GLIDE_HOLD,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_slides_to_the_new_figure() {
        let mut g = Glide::default();
        assert_eq!(g.step(0.0, 0, &[], false).done, 0.0);
        g.step(0.25, 1000, &[], false);
        let half = g.step(0.25 + 0.15, 1000, &[], false).done;
        assert!(half > 0.0 && half < 1000.0, "{half}");
        assert_eq!(g.step(5.0, 1000, &[], false).done, 1000.0);
    }
}
