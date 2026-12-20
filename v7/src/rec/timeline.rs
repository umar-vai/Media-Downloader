//! The media editor's timeline: the source cut into clips, each placed somewhere on one track.
//!
//! A clip shows `len` seconds of the source from `src`, starting at `at` on the timeline. Clips
//! never overlap and are kept in the order they play. With the magnetic timeline on, they sit end
//! to end from 0 (nothing can leave a gap); with it off, a clip can sit anywhere free, and the
//! space between clips plays black and silent.
//!
//! Every edit here is pure: a drag is worked out again each frame from the timeline as it was
//! when the drag began, so letting go anywhere, or moving back, is always exact.

use super::editor::Piece;

/// The shortest clip a cut or a trim can leave.
pub const MIN_LEN: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub id: u64,
    /// Where it starts in the source, and for how long (seconds).
    pub src: f64,
    pub len: f64,
    /// Where it starts on the timeline.
    pub at: f64,
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.at + self.len
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub clips: Vec<Clip>,
    pub source_len: f64,
    next_id: u64,
}

impl Timeline {
    /// The whole source as one clip.
    pub fn new(source_len: f64) -> Self {
        Timeline { clips: vec![Clip { id: 1, src: 0.0, len: source_len, at: 0.0 }], source_len, next_id: 2 }
    }

    /// Where the last clip ends.
    pub fn end(&self) -> f64 {
        self.clips.iter().map(Clip::end).fold(0.0, f64::max)
    }

    pub fn index(&self, id: u64) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// The clip under timeline time `t` (a clip's start belongs to it, its end to the next).
    pub fn clip_at(&self, t: f64) -> Option<usize> {
        self.clips.iter().position(|c| t >= c.at && t < c.end())
    }

    /// The source's second shown at timeline time `t`; `None` in a gap or past the end.
    pub fn source_time(&self, t: f64) -> Option<f64> {
        self.clip_at(t).map(|i| {
            let c = &self.clips[i];
            (c.src + (t - c.at)).min(c.src + c.len - 0.001)
        })
    }

    fn sort(&mut self) {
        self.clips.sort_by(|a, b| a.at.total_cmp(&b.at));
    }

    /// Clips end to end from 0, in the order they are in.
    pub fn pack(&mut self) {
        self.sort();
        let mut at = 0.0;
        for c in &mut self.clips {
            c.at = at;
            at += c.len;
        }
    }

    /// Every place an edit happens: 0, each clip's start and end.
    pub fn edit_points(&self) -> Vec<f64> {
        let mut v = vec![0.0];
        for c in &self.clips {
            v.push(c.at);
            v.push(c.end());
        }
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    }

    /// Cut the clip under `t` in two there; the right half's id, or `None` if nothing is cut
    /// (a gap, or too near an edge).
    pub fn split(&mut self, t: f64) -> Option<u64> {
        let i = self.clip_at(t)?;
        let c = self.clips[i];
        let left = t - c.at;
        if left < MIN_LEN || c.len - left < MIN_LEN {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.clips[i].len = left;
        self.clips.insert(i + 1, Clip { id, src: c.src + left, len: c.len - left, at: t });
        Some(id)
    }

    /// Take clips out. `ripple` (or a magnetic timeline) closes the space each leaves; otherwise
    /// it stays, black and silent.
    pub fn delete(&mut self, ids: &[u64], ripple: bool, magnetic: bool) {
        let gone: Vec<Clip> = self.clips.iter().filter(|c| ids.contains(&c.id)).copied().collect();
        if gone.is_empty() {
            return;
        }
        self.clips.retain(|c| !ids.contains(&c.id));
        if magnetic {
            self.pack();
        } else if ripple {
            // Each clip after a removed one moves back by the removed length before it.
            for c in &mut self.clips {
                let shift: f64 = gone.iter().filter(|g| g.at < c.at).map(|g| g.len).sum();
                c.at = (c.at - shift).max(0.0);
            }
            self.sort();
        }
    }

    /// Close every gap (the magnetic timeline does this after each edit).
    pub fn close_gaps(&mut self) {
        self.pack();
    }

    fn overlaps(clips: &[Clip]) -> bool {
        let mut v: Vec<&Clip> = clips.iter().collect();
        v.sort_by(|a, b| a.at.total_cmp(&b.at));
        v.windows(2).any(|w| w[0].end() > w[1].at + 1e-6) || v.first().is_some_and(|c| c.at < -1e-6)
    }

    /// The selected clips moved by `delta` seconds, as near to it as they can go without
    /// covering another clip. On a magnetic timeline they are lifted out and put back in where
    /// their start lands instead, and every clip closes up.
    pub fn moved(&self, ids: &[u64], delta: f64, magnetic: bool) -> Timeline {
        let mut out = self.clone();
        if ids.is_empty() {
            return out;
        }
        if magnetic {
            let moving: Vec<Clip> = self.clips.iter().filter(|c| ids.contains(&c.id)).copied().collect();
            let mut rest: Vec<Clip> = self.clips.iter().filter(|c| !ids.contains(&c.id)).copied().collect();
            let Some(first) = moving.first() else { return out };
            // Where the group's start lands on the timeline with the moved clips taken out.
            let before: f64 = self
                .clips
                .iter()
                .filter(|c| ids.contains(&c.id) && c.at < first.at)
                .map(|c| c.len)
                .sum();
            let drop = first.at - before + delta;
            let mut at = 0.0;
            let mut slot = rest.len();
            for (i, c) in rest.iter().enumerate() {
                if drop < at + c.len / 2.0 {
                    slot = i;
                    break;
                }
                at += c.len;
            }
            for (k, c) in moving.into_iter().enumerate() {
                rest.insert(slot + k, c);
            }
            let mut at = 0.0;
            for c in &mut rest {
                c.at = at;
                at += c.len;
            }
            out.clips = rest;
            return out;
        }
        let sel: Vec<Clip> = self.clips.iter().filter(|c| ids.contains(&c.id)).copied().collect();
        let others: Vec<Clip> = self.clips.iter().filter(|c| !ids.contains(&c.id)).copied().collect();
        let min_at = sel.iter().map(|c| c.at).fold(f64::MAX, f64::min);
        // Every delta that puts a selected clip edge to edge with another, or at 0.
        let mut tries = vec![delta, -min_at];
        for s in &sel {
            for o in &others {
                tries.push(o.at - s.end());
                tries.push(o.end() - s.at);
            }
        }
        tries.sort_by(|a, b| (a - delta).abs().total_cmp(&(b - delta).abs()));
        for d in tries {
            let mut all = others.clone();
            all.extend(sel.iter().map(|c| Clip { at: c.at + d, ..*c }));
            if !Self::overlaps(&all) {
                out.clips = all;
                out.sort();
                return out;
            }
        }
        out
    }

    /// A clip's edge dragged by `delta` seconds: as far as its source, its neighbours and
    /// [`MIN_LEN`] let it. On a magnetic timeline the clips after it follow (a ripple trim).
    pub fn trimmed(&self, id: u64, edge: Edge, delta: f64, magnetic: bool) -> Timeline {
        let mut out = self.clone();
        let Some(i) = self.index(id) else { return out };
        let c = self.clips[i];
        let prev_end = if i > 0 { self.clips[i - 1].end() } else { 0.0 };
        let next_at = self.clips.get(i + 1).map_or(f64::MAX, |n| n.at);
        match edge {
            Edge::Left => {
                // Moving the left edge by d: src + d, len - d, at + d (in place when magnetic).
                let mut lo = -c.src;
                if !magnetic {
                    lo = lo.max(prev_end - c.at);
                }
                let d = delta.clamp(lo, c.len - MIN_LEN);
                let n = &mut out.clips[i];
                n.src += d;
                n.len -= d;
                n.at += d;
            }
            Edge::Right => {
                let mut hi = self.source_len - (c.src + c.len);
                if !magnetic {
                    hi = hi.min(next_at - c.end());
                }
                let d = delta.clamp(MIN_LEN - c.len, hi.max(MIN_LEN - c.len));
                out.clips[i].len += d;
            }
        }
        if magnetic {
            out.pack();
        }
        out
    }

    /// What the export keeps, in order: clips as source stretches, and gaps as black, silent
    /// ones. `range` limits it to the in and out marks.
    pub fn pieces(&self, range: Option<(f64, f64)>) -> Vec<Piece> {
        let (from, to) = range.unwrap_or((0.0, self.end()));
        let mut out = Vec::new();
        let gap = |out: &mut Vec<Piece>, mut len: f64| {
            // A gap is black frames trimmed from the source itself, so no longer than it.
            let most = self.source_len.max(MIN_LEN);
            while len > 0.005 {
                let l = len.min(most);
                out.push(Piece { start: 0.0, end: l, gap: true });
                len -= l;
            }
        };
        let mut at = from;
        for c in &self.clips {
            let (a, b) = (c.at.max(from), c.end().min(to));
            if b - a < 0.005 {
                continue;
            }
            if a > at {
                gap(&mut out, a - at);
            }
            let s = c.src + (a - c.at);
            out.push(Piece { start: s, end: s + (b - a), gap: false });
            at = b;
        }
        if range.is_some() && to > at {
            gap(&mut out, to - at);
        }
        out
    }

    /// The whole source, once, uncut.
    pub fn is_untouched(&self) -> bool {
        self.clips.len() == 1 && self.clips[0].src == 0.0 && self.clips[0].at == 0.0 && (self.clips[0].len - self.source_len).abs() < 1e-9
    }
}

/// `t` moved onto the nearest of `targets` within `tolerance` (seconds).
pub fn snap(t: f64, targets: &[f64], tolerance: f64) -> Option<f64> {
    targets
        .iter()
        .copied()
        .filter(|s| (s - t).abs() <= tolerance)
        .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

/// Undo and redo for the timeline and the marks.
pub struct History<T: Clone> {
    past: Vec<T>,
    future: Vec<T>,
}

impl<T: Clone> Default for History<T> {
    fn default() -> Self {
        History { past: Vec::new(), future: Vec::new() }
    }
}

impl<T: Clone + PartialEq> History<T> {
    /// Keep `before` (the state an edit is about to change), unless nothing changed.
    pub fn record(&mut self, before: T, after: &T) {
        if &before == after {
            return;
        }
        self.past.push(before);
        if self.past.len() > 200 {
            self.past.remove(0);
        }
        self.future.clear();
    }

    pub fn undo(&mut self, now: &T) -> Option<T> {
        let s = self.past.pop()?;
        self.future.push(now.clone());
        Some(s)
    }

    pub fn redo(&mut self, now: &T) -> Option<T> {
        let s = self.future.pop()?;
        self.past.push(now.clone());
        Some(s)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Timeline {
        // 0-10 | 10-20 | 20-30 of a 30 s source.
        let mut t = Timeline::new(30.0);
        t.split(10.0);
        t.split(20.0);
        t
    }

    fn ids(t: &Timeline) -> Vec<u64> {
        t.clips.iter().map(|c| c.id).collect()
    }

    #[test]
    fn a_cut_makes_two_clips_that_play_the_same() {
        let mut t = Timeline::new(30.0);
        let id = t.split(12.5).unwrap();
        assert_eq!(t.clips.len(), 2);
        assert_eq!(t.clips[1], Clip { id, src: 12.5, len: 17.5, at: 12.5 });
        assert_eq!(t.source_time(20.0), Some(20.0));
        // Not on an edge, nor in nothing.
        assert_eq!(t.split(12.5), None);
        assert_eq!(t.split(40.0), None);
    }

    #[test]
    fn lift_leaves_a_gap_and_ripple_closes_it() {
        let mut lift = three();
        let mid = lift.clips[1].id;
        lift.delete(&[mid], false, false);
        assert_eq!(lift.end(), 30.0);
        assert_eq!(lift.source_time(15.0), None);
        let p = lift.pieces(None);
        assert_eq!(p.len(), 3);
        assert!(p[1].gap && (p[1].end - p[1].start - 10.0).abs() < 1e-9);

        let mut ripple = three();
        ripple.delete(&[mid], true, false);
        assert_eq!(ripple.end(), 20.0);
        assert_eq!(ripple.source_time(15.0), Some(25.0));
    }

    #[test]
    fn a_magnetic_move_reorders() {
        let t = three();
        let first = t.clips[0].id;
        // Drag the first clip past the middle of the last one.
        let m = t.moved(&[first], 22.0, true);
        assert_eq!(ids(&m), vec![t.clips[1].id, t.clips[2].id, first]);
        assert_eq!(m.clips[2].at, 20.0);
        assert_eq!(m.source_time(25.0), Some(5.0));
        // A small drag puts it back where it was.
        assert_eq!(t.moved(&[first], 3.0, true), t);
    }

    #[test]
    fn a_free_move_stops_at_its_neighbour() {
        let mut t = three();
        let last = t.clips[2].id;
        t.delete(&[t.clips[1].id], false, false);
        // Room from 10 to 20: the last clip can come back 10 s, no more.
        let m = t.moved(&[last], -15.0, false);
        assert_eq!(m.clips[1].at, 10.0);
        let m = t.moved(&[last], -4.0, false);
        assert_eq!(m.clips[1].at, 16.0);
        // And forward as far as it likes.
        assert_eq!(t.moved(&[last], 5.0, false).end(), 35.0);
    }

    #[test]
    fn trims_respect_the_source_and_neighbours() {
        let t = three();
        let mid = t.clips[1].id;
        // Free: the middle clip's left edge can't go into the first clip.
        let a = t.trimmed(mid, Edge::Left, -5.0, false);
        assert_eq!(a.clips[1].at, 10.0);
        let b = t.trimmed(mid, Edge::Left, 4.0, false);
        assert_eq!((b.clips[1].src, b.clips[1].len, b.clips[1].at), (14.0, 6.0, 14.0));
        // Magnetic: the clips after it follow.
        let c = t.trimmed(mid, Edge::Right, -6.0, true);
        assert_eq!(c.end(), 24.0);
        assert_eq!(c.clips[2].at, 14.0);
        // Never shorter than MIN_LEN, never past the source.
        let d = t.trimmed(mid, Edge::Right, -100.0, true);
        assert!((d.clips[1].len - MIN_LEN).abs() < 1e-9);
        let last = t.clips[2].id;
        assert_eq!(t.trimmed(last, Edge::Right, 10.0, true).end(), 30.0);
    }

    #[test]
    fn pieces_follow_the_marks() {
        let t = three();
        let p = t.pieces(Some((5.0, 25.0)));
        let kept: f64 = p.iter().map(|p| p.end - p.start).sum();
        assert!((kept - 20.0).abs() < 1e-9);
        assert_eq!(p[0].start, 5.0);
        assert!(Timeline::new(30.0).is_untouched());
    }

    #[test]
    fn snapping_and_history() {
        assert_eq!(snap(9.9, &[0.0, 10.0, 20.0], 0.2), Some(10.0));
        assert_eq!(snap(9.0, &[0.0, 10.0], 0.2), None);
        let mut h = History::default();
        h.record(1, &2);
        h.record(2, &2); // nothing changed: not kept
        assert_eq!(h.undo(&2), Some(1));
        assert_eq!(h.redo(&1), Some(2));
        assert!(!h.can_redo());
    }
}
