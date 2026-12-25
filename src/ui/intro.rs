//! The opening animation, the same one that plays when the laptop's lid is lifted: the picture
//! rises out of a blur from its bottom edge, sharpening as a soft light slides up over it.
//! The sums are those of lid-open's effect.hlsl, worked out here for something small.

/// Seconds. The lid's own animation takes 0.4.
pub const LENGTH: f32 = 0.5;

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quick off the mark, long gentle finish.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - (1.0 - t).powf(2.4);
    u * (0.35 + 0.65 * t.powf(0.35))
}

/// Three box blurs, close enough to a gaussian. Premultiplied BGRA in and out.
fn blur(src: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let mut a = src.to_vec();
    let mut b = vec![0u8; a.len()];
    let pass = |src: &[u8], dst: &mut [u8], lines: usize, len: usize, step: usize, stride: usize| {
        let n = (2 * r + 1) as u32;
        for l in 0..lines {
            for c in 0..4 {
                let at = |i: isize| {
                    if i < 0 || i >= len as isize {
                        0
                    } else {
                        src[(l * stride + i as usize * step) * 4 + c] as u32
                    }
                };
                let mut sum: u32 = (0..=r as isize).map(at).sum();
                for i in 0..len as isize {
                    dst[(l * stride + i as usize * step) * 4 + c] = (sum / n) as u8;
                    sum = sum + at(i + r as isize + 1) - at(i - r as isize);
                }
            }
        }
    };
    for _ in 0..3 {
        pass(&a, &mut b, h, w, 1, w);
        pass(&b, &mut a, w, h, w, 1);
    }
    a
}

/// Something finished, taken apart. All images cover just its bounding box.
pub struct Layers {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    radius: f32,
    panel: Vec<u8>,
    icons: [Vec<u8>; 3], // sharp, soft, softest
}

impl Layers {
    /// `area` is the panel as x, y, width, height.
    pub fn new(panel: &[u8], icons: &[u8], stride: usize, area: [f32; 4], radius: f32, scale: f32) -> Self {
        let rows = panel.len() / 4 / stride;
        let (x, y) = (area[0].floor().max(0.0) as usize, area[1].floor().max(0.0) as usize);
        let w = ((area[0] + area[2]).ceil() as usize).min(stride) - x;
        let h = ((area[1] + area[3]).ceil() as usize).min(rows) - y;
        let crop = |src: &[u8]| {
            (y..y + h).flat_map(|r| src[(r * stride + x) * 4..][..w * 4].iter().copied()).collect::<Vec<u8>>()
        };
        let sharp = crop(icons);
        let soft = blur(&sharp, w, h, (2.2 * scale).round() as usize);
        let softest = blur(&sharp, w, h, (6.0 * scale).round() as usize);
        Layers { x, y, w, h, radius, panel: crop(panel), icons: [sharp, soft, softest] }
    }

    /// One pixel between four of them, `amount` 0 sharp to 1 fully blurred. Premultiplied BGRA.
    fn sample(&self, x: f32, y: f32, amount: f32) -> [f32; 4] {
        let (x, y) = ((x - 0.5).clamp(0.0, self.w as f32 - 1.0), (y - 0.5).clamp(0.0, self.h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let k = amount * 2.0;
        let (a, b, f) = if k < 1.0 { (0, 1, k) } else { (1, 2, k - 1.0) };
        let mut out = [0.0; 4];
        for (px, py, share) in
            [(x0, y0, (1.0 - fx) * (1.0 - fy)), (x1, y0, fx * (1.0 - fy)), (x0, y1, (1.0 - fx) * fy), (x1, y1, fx * fy)]
        {
            if share > 0.0 {
                let i = (py * self.w + px) * 4;
                for (c, o) in out.iter_mut().enumerate() {
                    *o += share * (self.icons[a][i + c] as f32 * (1.0 - f) + self.icons[b][i + c] as f32 * f);
                }
            }
        }
        out.map(|v| v / 255.0)
    }

    /// Draw the moment `t` (seconds) into a full canvas of premultiplied BGRA.
    pub fn draw(&self, t: f32, out: &mut [u8], stride: usize) {
        out.fill(0);
        let rows = out.len() / 4 / stride;
        let first = self.y.min(rows);
        let last = (self.y + self.h).min(rows);
        // A handful of threads keeps this well inside one frame, even on a slow core.
        let band = (last - first).div_ceil(4).max(1);
        std::thread::scope(|s| {
            for (n, part) in out[first * stride * 4..last * stride * 4].chunks_mut(band * stride * 4).enumerate() {
                s.spawn(move || {
                    for (r, row) in part.chunks_mut(stride * 4).enumerate() {
                        self.draw_row(t, n * band + r, &mut row[self.x * 4..(self.x + self.w) * 4]);
                    }
                });
            }
        });
    }

    fn draw_row(&self, t: f32, y: usize, row: &mut [u8]) {
        let (w, h) = (self.w as f32, self.h as f32);
        let open = ease(t / LENGTH);
        let shut = 1.0 - open;
        let fy = y as f32 + 0.5;
        let up = 1.0 - fy / h; // height above the bottom edge
        let fade = smooth(0.0, 0.12, open) * (1.0 - smooth(0.72, 1.0, open));

        for x in 0..self.w {
            let fx = x as f32 + 0.5;
            let at = (y * self.w + x) * 4;

            // Distance inwards from the rounded edge.
            let (qx, qy) = ((fx - w / 2.0).abs() - w / 2.0 + self.radius, (fy - h / 2.0).abs() - h / 2.0 + self.radius);
            let inside = self.radius - (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0));
            let cover = (inside + 0.5).clamp(0.0, 1.0);
            if cover == 0.0 {
                continue;
            }

            // Focus and light climb from the bottom; the middle leads the ends slightly.
            let side = (fx / w - 0.5).abs() * 2.0;
            let reach = open * 2.05 - up * 0.95 - side * side * 0.10;
            let (lit, sharp) =
                if open >= 1.0 { (1.0, 1.0) } else { (smooth(0.0, 0.62, reach), smooth(0.12, 1.0, reach)) };

            // It starts larger and settles, more so towards the top. Half as much sideways as on
            // the whole screen: this is many times wider than it is tall.
            let from_x = w / 2.0 + (fx - w / 2.0) * (1.0 - shut * (0.03 + 0.085 * up));
            let from_y = h * (1.0 - up * (1.0 - shut * 0.20));
            let icon = self.sample(from_x, from_y, 1.0 - sharp).map(|v| v * lit);
            let base = self.panel[at..at + 4].iter().map(|v| *v as f32 / 255.0 * lit);

            // Light sliding up the glass, slightly tilted.
            let streak = reach - 0.36 + (fx / w - 0.5) * 0.10;
            let band = (-streak * streak * 46.0).exp() + 0.35 * (-streak * streak * 700.0).exp();
            let light = band * fade * cover * 0.17;

            let px = &mut row[x * 4..][..4];
            let mut out = [0.0f32; 4];
            for (c, b) in base.enumerate() {
                out[c] = icon[c] + b * (1.0 - icon[3]);
            }
            let alpha = out[3] + (1.0 - out[3]) * light;
            for c in 0..3 {
                let v = out[c] + (alpha - out[c]).max(0.0) * light * [0.94, 0.975, 1.0][c];
                px[c] = (v.min(alpha) * 255.0 + 0.5) as u8;
            }
            px[3] = (alpha.min(1.0) * 255.0 + 0.5) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 400;
    const H: usize = 60;

    fn frame(open_at: f32) -> Vec<u8> {
        let panel: Vec<u8> = (0..W * H).flat_map(|_| [30, 30, 30, 200]).collect();
        let icons: Vec<u8> =
            (0..W * H).flat_map(|i| if i % W > 100 && i % W < 140 { [200, 100, 50, 255] } else { [0; 4] }).collect();
        let l = Layers::new(&panel, &icons, W, [0.0, 0.0, W as f32, H as f32], 18.0, 1.0);
        let mut out = vec![9u8; W * H * 4];
        l.draw(LENGTH * open_at, &mut out, W);
        out
    }

    #[test]
    fn ends_on_exactly_the_picture() {
        let out = frame(1.0);
        let px = |x: usize| &out[(30 * W + x) * 4..][..4];
        assert_eq!((px(120), px(300)), (&[200, 100, 50, 255][..], &[30, 30, 30, 200][..]));
        assert_eq!(
            (px(101), px(100)),
            (&[200, 100, 50, 255][..], &[30, 30, 30, 200][..]),
            "edges are sharp and in place"
        );
    }

    #[test]
    fn starts_from_nothing_and_stays_premultiplied() {
        assert!(frame(0.0).iter().all(|b| *b == 0));
        for i in 0..30 {
            assert!(frame(i as f32 / 30.0).chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])), "frame {i}");
        }
    }

    #[test]
    fn rises_from_the_bottom_evenly_to_both_sides() {
        let out = frame(0.3);
        let a = |x: usize, y: usize| out[(y * W + x) * 4 + 3];
        assert!(a(200, 56) > a(200, 30) && a(200, 30) > a(200, 4), "{} {} {}", a(200, 56), a(200, 30), a(200, 4));
        assert!(a(200, 20) >= a(30, 20) && a(200, 20) >= a(370, 20), "the middle leads");
    }

    #[test]
    fn blur_keeps_flat_areas_flat() {
        let src = vec![100u8; 60 * 60 * 4];
        let b = blur(&src, 60, 60, 3);
        assert!((b[(30 * 60 + 30) * 4] as i32 - 100).abs() <= 1);
    }
}
