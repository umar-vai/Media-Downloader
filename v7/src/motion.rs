//! Motion: short, interruptible transitions with the curves and times of the design skill
//! (.claude/skills/emil-design-eng, review-animations/STANDARDS.md).
//!
//! A value always moves from where it is drawn now, so a change of mind halfway turns it around
//! without a jump, and state never waits for it. With Windows' animations off, nothing moves:
//! only fades stay. What the keyboard does is never animated ([`snap`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use egui::{Color32, Context, Id, Pos2, Ui, emath::TSTransform};

/// How far a pressed control shrinks.
pub const PRESSED: f32 = 0.97;
/// Where a popup starts: never from nothing.
pub const POPUP_FROM: f32 = 0.95;

pub const PRESS: f64 = 0.12;
pub const RELEASE: f64 = 0.16;
pub const HOVER: f64 = 0.12;
pub const POPUP_IN: f64 = 0.15;
pub const POPUP_OUT: f64 = 0.10;
pub const MOVE: f64 = 0.20;
pub const APPEAR: f64 = 0.20;

/// The CSS cubic-bezier(x1, y1, x2, y2) at `x`.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let at = |a: f32, b: f32, t: f32| 3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t;
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Entering, leaving, pressing.
    Out,
    /// Moving on the screen.
    InOut,
    /// Hover and colours.
    Ease,
}

impl Curve {
    pub fn at(self, x: f32) -> f32 {
        match self {
            Curve::Out => bezier(0.23, 1.0, 0.32, 1.0, x),
            Curve::InOut => bezier(0.77, 0.0, 0.175, 1.0, x),
            Curve::Ease => bezier(0.25, 0.1, 0.25, 1.0, x),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Tween {
    from: f32,
    to: f32,
    start: f64,
    secs: f64,
    curve: Curve,
    seen: f64,
}

/// Not drawn for this long (the app draws every second at least): its window was closed.
const GONE: f64 = 1.5;

impl Tween {
    fn still(v: f32, now: f64) -> Self {
        Tween { from: v, to: v, start: now, secs: 0.0, curve: Curve::Out, seen: now }
    }

    fn value(&self, now: f64) -> f32 {
        if self.secs <= 0.0 || now >= self.start + self.secs {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.at(((now - self.start) / self.secs) as f32)
    }

    fn toward(&mut self, target: f32, secs: f64, curve: Curve, now: f64) -> f32 {
        if now - self.seen > GONE {
            *self = Tween::still(target, now);
        }
        self.seen = now;
        if target != self.to {
            *self = Tween { from: self.value(now), to: target, start: now, secs, curve, seen: now };
        }
        self.value(now)
    }
}

/// `target`, reached over `secs` from wherever the value is now. The first time it is there
/// already.
pub fn toward(ctx: &Context, id: Id, target: f32, secs: f64, curve: Curve) -> f32 {
    let id = id.with("motion");
    let now = ctx.input(|i| i.time);
    let mut t = ctx.data(|d| d.get_temp::<Tween>(id)).unwrap_or(Tween::still(target, now));
    let v = t.toward(target, secs, curve, now);
    ctx.data_mut(|d| d.insert_temp(id, t));
    if v != target {
        next_frame(ctx);
    }
    v
}

/// [`toward`] for something that moves or changes size: at its place at once when Windows'
/// animations are off.
pub fn slide(ctx: &Context, id: Id, target: f32, secs: f64, curve: Curve) -> f32 {
    if reduced() {
        snap(ctx, id, target);
        return target;
    }
    toward(ctx, id, target, secs, curve)
}

/// At `value` at once (what the keyboard did).
pub fn snap(ctx: &Context, id: Id, value: f32) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(id.with("motion"), Tween::still(value, now)));
}

/// 0 to 1 the first time `id` is drawn; 1 from then on.
pub fn appear(ctx: &Context, id: Id, secs: f64) -> f32 {
    let key = id.with("appear");
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or(key, now));
    let x = ((now - start) / secs) as f32;
    if x < 1.0 {
        next_frame(ctx);
    }
    Curve::Out.at(x)
}

/// [`appear`] plays again the next time.
pub fn reset(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.remove::<f64>(id.with("appear")));
}

/// Another frame for something moving. Drawing isn't held to the screen's refresh (see
/// main.rs), so it asks for one a little later and not at once: egui takes a frame's time (1/60 s)
/// off the wait.
pub fn next_frame(ctx: &Context) {
    ctx.request_repaint_after(Duration::from_millis(24));
}

/// The scale of a pressable control: smaller the moment it is pressed.
pub fn press(ctx: &Context, id: Id, down: bool) -> f32 {
    slide(ctx, id.with("press"), if down { PRESSED } else { 1.0 }, if down { PRESS } else { RELEASE }, Curve::Out)
}

/// How much the pointer is on a control, 0 to 1.
pub fn hover(ctx: &Context, id: Id, on: bool) -> f32 {
    toward(ctx, id.with("hover"), if on { 1.0 } else { 0.0 }, HOVER, Curve::Ease)
}

/// What `draw` draws, scaled by `s` around `center` (text and icons with it).
pub fn scaled<R>(ui: &mut Ui, center: Pos2, s: f32, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let (ctx, layer) = (ui.ctx().clone(), ui.layer_id());
    let from = ctx.graphics_mut(|g| g.entry(layer).next_idx());
    let out = draw(ui);
    if s != 1.0 {
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let to = list.next_idx();
            list.transform_range(from, to, TSTransform::new(center.to_vec2() * (1.0 - s), s));
        });
    }
    out
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    if t <= 0.0 {
        a
    } else if t >= 1.0 {
        b
    } else {
        a.lerp_to_gamma(b, t)
    }
}

/// Windows' "Animation effects" is off. Asked again every few seconds.
pub fn reduced() -> bool {
    static OFF: AtomicBool = AtomicBool::new(false);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs());
    if now.abs_diff(ASKED.load(Ordering::Relaxed)) >= 3 {
        ASKED.store(now, Ordering::Relaxed);
        #[cfg(windows)]
        OFF.store(!crate::win::animations_on(), Ordering::Relaxed);
    }
    OFF.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_start_and_end_where_they_should() {
        for c in [Curve::Out, Curve::InOut, Curve::Ease] {
            assert_eq!((c.at(0.0), c.at(1.0)), (0.0, 1.0));
            let mut last = 0.0;
            for i in 0..=100 {
                let v = c.at(i as f32 / 100.0);
                assert!(v >= last - 1e-4, "{c:?} goes back at {i}");
                last = v;
            }
        }
        // Fast at the start: most of the way in the first third.
        assert!(Curve::Out.at(0.3) > 0.7);
    }

    #[test]
    fn turned_around_halfway_it_goes_on_from_where_it_is() {
        let mut t = Tween::still(0.0, 0.0);
        t.toward(1.0, 0.2, Curve::Out, 0.0);
        for at in [0.06, 0.14] {
            let mut t = t;
            let before = t.toward(1.0, 0.2, Curve::Out, at);
            let after = t.toward(0.0, 0.1, Curve::Out, at);
            assert!((before - after).abs() < 1e-6, "jumped from {before} to {after}");
            assert_eq!(t.toward(0.0, 0.1, Curve::Out, at + 0.1), 0.0);
        }
    }

    #[test]
    fn a_window_opened_again_does_not_finish_an_old_motion() {
        let mut t = Tween::still(0.0, 0.0);
        t.toward(1.0, 0.2, Curve::Out, 0.0);
        assert_eq!(t.toward(0.0, 0.2, Curve::Out, 60.0), 0.0);
    }
}
