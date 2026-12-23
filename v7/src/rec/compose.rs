//! A recording's picture: what goes on top of the captured screen (the pointer, its clicks, the
//! webcam, a logo or text), its size, and the colours the encoder takes (NV12).

/// Pixels in BGRA, row after row.
#[derive(Clone, Default)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        let mut px = vec![0; w * h * 4];
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Canvas { w, h, px }
    }

    pub fn fit(&mut self, w: usize, h: usize) {
        if (self.w, self.h) != (w, h) {
            *self = Canvas::new(w, h);
        }
    }

    pub fn clear(&mut self) {
        self.px.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[0, 0, 0, 255]));
    }

    pub fn copy_from(&mut self, o: &Canvas) {
        (self.w, self.h) = (o.w, o.h);
        self.px.clear();
        self.px.extend_from_slice(&o.px);
    }

    fn over(&mut self, x: i32, y: i32, c: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 4;
        for (p, c) in self.px[i..i + 3].iter_mut().zip(c) {
            *p = (*p as f32 + (c as f32 - *p as f32) * a.min(1.0)).round() as u8;
        }
    }

    /// A disc, or a ring `width` wide. `color` is BGR.
    pub fn circle(&mut self, x: f32, y: f32, r: f32, width: Option<f32>, color: [u8; 3], alpha: f32) {
        let e = r + 1.0;
        for py in (y - e).floor() as i32..=(y + e).ceil() as i32 {
            for px in (x - e).floor() as i32..=(x + e).ceil() as i32 {
                let d = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
                let mut cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if let Some(w) = width {
                    cover = cover.min((d - (r - w) + 0.5).clamp(0.0, 1.0));
                }
                self.over(px, py, color, cover * alpha);
            }
        }
    }

    /// An image with premultiplied alpha, `alpha` over all.
    pub fn image(&mut self, img: &Canvas, x: i32, y: i32, alpha: f32) {
        let a = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        for sy in (-y).max(0)..(img.h as i32).min(self.h as i32 - y) {
            for sx in (-x).max(0)..(img.w as i32).min(self.w as i32 - x) {
                let s = (sy as usize * img.w + sx as usize) * 4;
                let d = ((sy + y) as usize * self.w + (sx + x) as usize) * 4;
                let s = &img.px[s..s + 4];
                if s[3] == 0 {
                    continue;
                }
                let keep = 255 - (s[3] as u32 * a >> 8);
                for (p, c) in self.px[d..d + 3].iter_mut().zip(s) {
                    *p = ((*c as u32 * a >> 8) + (*p as u32 * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

/// Bands of rows done at once on a few processors when there is enough to do.
fn bands(rows: usize, step: usize, pixels: usize) -> Vec<(usize, usize)> {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let n = (pixels / 500_000).clamp(1, (cores / 2).clamp(1, 4));
    let each = (rows / n).next_multiple_of(step).max(step);
    (0..rows).step_by(each).map(|a| (a, (a + each).min(rows))).collect()
}

/// `src` at the size of `out` (which has its size already), smoothly.
pub fn scale(src: &Canvas, out: &mut Canvas) {
    if (src.w, src.h) == (out.w, out.h) {
        out.px.copy_from_slice(&src.px);
        return;
    }
    if src.w == 0 || src.h == 0 || out.w == 0 || out.h == 0 {
        return;
    }
    // Far smaller: by halves first, or thin lines and letters fall between the pixels looked at.
    if src.w >= out.w * 2 && src.h >= out.h * 2 {
        let mut half = Canvas { w: src.w / 2, h: src.h / 2, px: vec![0; (src.w / 2) * (src.h / 2) * 4] };
        for y in 0..half.h {
            let (a, b) = (&src.px[y * 2 * src.w * 4..], &src.px[(y * 2 + 1) * src.w * 4..]);
            for (x, p) in half.px[y * half.w * 4..(y + 1) * half.w * 4].chunks_exact_mut(4).enumerate() {
                for (c, p) in p.iter_mut().enumerate() {
                    let i = x * 8 + c;
                    *p = ((a[i] as u32 + a[i + 4] as u32 + b[i] as u32 + b[i + 4] as u32 + 2) / 4) as u8;
                }
            }
        }
        return scale(&half, out);
    }
    let along = |i: usize, from: usize, to: usize| {
        let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, (from - 1) as f32);
        let a = at as usize;
        (a, (a + 1).min(from - 1), ((at - a as f32) * 256.0) as u32)
    };
    let columns: Vec<(usize, usize, u32)> = (0..out.w).map(|x| along(x, src.w, out.w)).map(|(a, b, f)| (a * 4, b * 4, f)).collect();
    let (w, h) = (out.w, out.h);
    std::thread::scope(|s| {
        let mut rest = &mut out.px[..];
        for (from, to) in bands(h, 1, w * h) {
            let (part, tail) = rest.split_at_mut((to - from) * w * 4);
            rest = tail;
            let columns = &columns;
            s.spawn(move || {
                for (y, row) in (from..to).zip(part.chunks_exact_mut(w * 4)) {
                    let (ya, yb, fy) = along(y, src.h, h);
                    let (a, b) = (&src.px[ya * src.w * 4..(ya + 1) * src.w * 4], &src.px[yb * src.w * 4..(yb + 1) * src.w * 4]);
                    for (p, &(l, r, fx)) in row.chunks_exact_mut(4).zip(columns) {
                        for c in 0..4 {
                            let top = a[l + c] as u32 * (256 - fx) + a[r + c] as u32 * fx;
                            let low = b[l + c] as u32 * (256 - fx) + b[r + c] as u32 * fx;
                            p[c] = ((top * (256 - fy) + low * fy + (1 << 15)) >> 16) as u8;
                        }
                    }
                }
            });
        }
    });
}

/// The largest size of `w`×`h`'s shape inside `max_w`×`max_h`.
pub fn inside(w: usize, h: usize, max_w: usize, max_h: usize) -> (usize, usize) {
    let k = (max_w as f64 / w.max(1) as f64).min(max_h as f64 / h.max(1) as f64);
    (((w as f64 * k).round() as usize).clamp(1, max_w), ((h as f64 * k).round() as usize).clamp(1, max_h))
}

/// `src` whole in the middle of `out`, black around it.
pub fn letterbox(src: &Canvas, out: &mut Canvas) {
    if (src.w, src.h) == (out.w, out.h) {
        out.px.copy_from_slice(&src.px);
        return;
    }
    let (w, h) = inside(src.w, src.h, out.w, out.h);
    let mut fit = Canvas { w, h, px: vec![0; w * h * 4] };
    scale(src, &mut fit);
    out.clear();
    let (x, y) = ((out.w - w) / 2, (out.h - h) / 2);
    for r in 0..h {
        let to = ((y + r) * out.w + x) * 4;
        out.px[to..to + w * 4].copy_from_slice(&fit.px[r * w * 4..(r + 1) * w * 4]);
    }
}

/// Red, green and blue's share of brightness, and of the two colour differences, times 65536.
struct Matrix {
    y: [i32; 3],
    u: [i32; 3],
    v: [i32; 3],
}

fn matrix(hd: bool) -> Matrix {
    let (kr, kb) = if hd { (0.2126, 0.0722) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    let f = |v: f64, top: f64| (v * top / 255.0 * 65536.0).round() as i32;
    let (cb, cr) = (2.0 * (1.0 - kb), 2.0 * (1.0 - kr));
    // In the pixels' order: blue, green, red.
    Matrix {
        y: [f(kb, 219.0), f(kg, 219.0), f(kr, 219.0)],
        u: [f((1.0 - kb) / cb, 224.0), f(-kg / cb, 224.0), f(-kr / cb, 224.0)],
        v: [f(-kb / cr, 224.0), f(-kg / cr, 224.0), f((1.0 - kr) / cr, 224.0)],
    }
}

/// Two rows of pixels to two of brightness and one of colour.
#[inline(always)]
fn pair(a: &[u8], b: &[u8], ya: &mut [u8], yb: &mut [u8], uv: &mut [u8], m: &Matrix) {
    for (row, out) in [(a, ya), (b, yb)] {
        for (p, y) in row.chunks_exact(4).zip(out) {
            *y = ((p[0] as i32 * m.y[0] + p[1] as i32 * m.y[1] + p[2] as i32 * m.y[2] + (16 << 16) + (1 << 15)) >> 16) as u8;
        }
    }
    for ((a, b), o) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(uv.chunks_exact_mut(2)) {
        let s = |c: usize| a[c] as i32 + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32;
        let (bl, g, r) = (s(0), s(1), s(2));
        o[0] = ((bl * m.u[0] + g * m.u[1] + r * m.u[2] + (128 << 18) + (1 << 17)) >> 18) as u8;
        o[1] = ((bl * m.v[0] + g * m.v[1] + r * m.v[2] + (128 << 18) + (1 << 17)) >> 18) as u8;
    }
}

fn rows(px: &[u8], w: usize, y: &mut [u8], uv: &mut [u8], m: &Matrix) {
    #[inline(always)]
    fn all(px: &[u8], w: usize, y: &mut [u8], uv: &mut [u8], m: &Matrix) {
        for ((px, y), uv) in px.chunks_exact(w * 8).zip(y.chunks_exact_mut(w * 2)).zip(uv.chunks_exact_mut(w)) {
            let (a, b) = px.split_at(w * 4);
            let (ya, yb) = y.split_at_mut(w);
            pair(a, b, ya, yb, uv, m);
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide(px: &[u8], w: usize, y: &mut [u8], uv: &mut [u8], m: &Matrix) {
            all(px, w, y, uv, m)
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            // The same code, made for the wider registers this processor has.
            return unsafe { wide(px, w, y, uv, m) };
        }
    }
    all(px, w, y, uv, m)
}

/// The picture as the encoder takes it: brightness, then colour at half the size. Even sizes.
pub fn to_nv12(c: &Canvas, out: &mut [u8], hd: bool) {
    let m = matrix(hd);
    let (mut y, mut uv) = out.split_at_mut(c.w * c.h);
    std::thread::scope(|s| {
        let bands = bands(c.h, 2, c.w * c.h);
        let n = bands.len();
        for (i, (from, to)) in bands.into_iter().enumerate() {
            let (y1, y2) = y.split_at_mut((to - from) * c.w);
            let (uv1, uv2) = uv.split_at_mut((to - from) / 2 * c.w);
            (y, uv) = (y2, uv2);
            let px = &c.px[from * c.w * 4..to * c.w * 4];
            let m = &m;
            if i + 1 == n {
                rows(px, c.w, y1, uv1, m);
            } else {
                s.spawn(move || rows(px, c.w, y1, uv1, m));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(w: usize, h: usize, bgr: [u8; 3]) -> Canvas {
        let mut c = Canvas::new(w, h);
        c.px.chunks_exact_mut(4).for_each(|p| p[..3].copy_from_slice(&bgr));
        c
    }

    #[test]
    fn colours_are_the_standards_own() {
        // (B, G, R) → (Y, Cb, Cr), limited range, BT.709 then BT.601.
        for (bgr, hd, want) in [
            ([255, 255, 255], true, [235, 128, 128]),
            ([0, 0, 0], true, [16, 128, 128]),
            ([0, 0, 255], true, [63, 102, 240]),
            ([0, 255, 0], true, [173, 42, 26]),
            ([255, 0, 0], true, [32, 240, 118]),
            ([0, 0, 255], false, [81, 90, 240]),
            ([0, 255, 0], false, [145, 54, 34]),
        ] {
            let c = filled(64, 34, bgr);
            let mut out = vec![0; 64 * 34 * 3 / 2];
            to_nv12(&c, &mut out, hd);
            let got = [out[0], out[64 * 34], out[64 * 34 + 1]];
            assert!(got.iter().zip(want).all(|(a, b): (&u8, i32)| (*a as i32 - b).abs() <= 1), "{bgr:?} {hd}: {got:?}, not {want:?}");
            assert!(out[..64 * 34].iter().all(|v| *v == out[0]));
        }
    }

    #[test]
    fn a_large_picture_done_in_bands_is_whole() {
        let mut c = Canvas::new(1922, 1082);
        for (i, p) in c.px.chunks_exact_mut(4).enumerate() {
            p[..3].fill((i / 1922 % 256) as u8);
        }
        let mut out = vec![7; 1922 * 1082 * 3 / 2];
        to_nv12(&c, &mut out, true);
        for y in 0..1082 {
            let want = 16.0 + (y % 256) as f32 * 219.0 / 255.0;
            assert!((out[y * 1922] as f32 - want).abs() <= 1.0 && (out[y * 1922 + 1921] as f32 - want).abs() <= 1.0, "row {y}");
        }
        assert!(out[1922 * 1082..].iter().all(|v| *v == 128));
    }

    #[test]
    fn scaling_keeps_the_picture_and_a_window_that_changed_shape_gets_black_beside_it() {
        let mut out = Canvas::new(100, 50);
        scale(&filled(333, 171, [10, 200, 30]), &mut out);
        assert!(out.px.chunks_exact(4).all(|p| p == [10, 200, 30, 255]));
        letterbox(&filled(50, 50, [9, 9, 9]), &mut out);
        assert_eq!((out.px[24 * 4], out.px[25 * 4], out.px[74 * 4], out.px[75 * 4]), (0, 9, 9, 0));
    }

    #[test]
    fn drawing_past_an_edge_is_cut_off() {
        let mut c = Canvas::new(20, 20);
        c.circle(0.0, 0.0, 30.0, None, [0, 0, 255], 1.0);
        assert_eq!(&c.px[..3], [0, 0, 255]);
        let img = filled(10, 10, [255, 0, 0]);
        for (x, y) in [(-5, -5), (15, 15), (40, 40), (-40, 3)] {
            c.image(&img, x, y, 1.0);
        }
        assert_eq!(&c.px[..3], [255, 0, 0]);
    }

    /// `cargo test --release -- --ignored --nocapture how_long`
    #[test]
    #[ignore = "measures this computer"]
    fn how_long_a_picture_takes() {
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let c = filled(w, h, [40, 80, 120]);
            let mut out = vec![0; w * h * 3 / 2];
            let mut small = Canvas::new(w * 2 / 3, h * 2 / 3);
            let time = |f: &mut dyn FnMut()| {
                let t = std::time::Instant::now();
                (0..50).for_each(|_| f());
                t.elapsed().as_secs_f64() * 20.0
            };
            let a = time(&mut || to_nv12(&c, &mut out, true));
            let b = time(&mut || scale(&c, &mut small));
            println!("{w}x{h}: colours {a:.2} ms, scaling {b:.2} ms");
        }
    }
}
