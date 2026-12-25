//! Direct2D drawing into a per-pixel-alpha layered window.

use crate::ui::icons::Tile;
use std::cell::RefCell;
use std::mem::ManuallyDrop;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
use windows_numerics::{Matrix3x2, Vector2};

pub type Rgba = (f32, f32, f32, f32);

pub struct Canvas {
    factory: ID2D1Factory,
    round_caps: ID2D1StrokeStyle,
    rt: ID2D1DCRenderTarget,
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    pub w: i32,
    pub h: i32,
    dw: IDWriteFactory,
    pub label: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub glyph: IDWriteTextFormat,
    /// Small symbols: chevrons, locks and ticks.
    pub mark: IDWriteTextFormat,
    /// Left-aligned, cut short with an ellipsis: menu items and menu section titles.
    pub row: IDWriteTextFormat,
    pub head: IDWriteTextFormat,
    pub caption: IDWriteTextFormat,
    /// Centred: the clock, the temperature and the battery's number.
    pub big: IDWriteTextFormat,
    pub number: IDWriteTextFormat,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

// Never released by the thread's own end: Direct2D waits for its helper threads then, which wait for
// Windows, which waits for the thread that is ending. `forget` does it at a safe moment.
thread_local!(static MINE: RefCell<ManuallyDrop<Option<ID2D1Factory>>> = const { RefCell::new(ManuallyDrop::new(None)) });

/// Let go of this thread's drawing engine. The next canvas brings a new one.
pub fn forget() {
    drop(MINE.with_borrow_mut(|f| f.take()));
}

/// One for all canvases of a thread: each is a drawing engine of its own.
unsafe fn factory() -> Result<ID2D1Factory> {
    if let Some(f) = MINE.with_borrow(|f| (**f).clone()) {
        return Ok(f);
    }
    let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
    MINE.with_borrow_mut(|m| **m = Some(f.clone()));
    Ok(f)
}

unsafe fn surface(w: i32, h: i32) -> Result<(HDC, HBITMAP, HGDIOBJ)> {
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    let mut bits = std::ptr::null_mut();
    let dib = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
    let old = SelectObject(dc, dib.into());
    Ok((dc, dib, old))
}

/// How strong the light is at an angle around the card, 0 to 1. Three swells of different lengths
/// run at different speeds, so it is never even and never quite repeats.
fn swell(angle: f32, seconds: f32) -> f32 {
    let one = |times: f32, speed: f32, start: f32| 0.5 + 0.5 * (times * angle - speed * seconds + start).cos();
    let long = one(1.0, 1.7, 0.0);
    0.06 + 0.62 * long * long + 0.22 * one(2.0, 2.5, 1.1) * long + 0.10 * one(3.0, 4.1, 2.3)
}

fn wave(w: usize, h: usize, radius: f32, s: f32, c: Rgba, seconds: f32) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 + 0.5 - hw, y as f32 + 0.5 - hh);
            // How far inside the rounded edge.
            let (qx, qy) = (dx.abs() - hw + radius, dy.abs() - hh + radius);
            let deep = radius - qx.max(0.0).hypot(qy.max(0.0)) - qx.max(qy).min(0.0);
            if deep <= 0.0 || deep > 48.0 * s {
                continue;
            }
            let k = swell((dy / hh).atan2(dx / hw), seconds);
            // Where it is stronger it also reaches further in, like the crest of a wave.
            let reach = (4.0 + 17.0 * k) * s;
            let edge = (1.0 - deep / (1.6 * s)).max(0.0) * 0.5;
            let a = (c.3 * k * ((-(deep / reach).powi(2)).exp() + edge) * deep.min(1.0)).min(1.0);
            let p = (y * w + x) * 4;
            for (n, v) in [c.2, c.1, c.0, 1.0].into_iter().enumerate() {
                px[p + n] = (v * a * 255.0 + 0.5) as u8;
            }
        }
    }
    px
}

impl Canvas {
    pub fn new(w: i32, h: i32, scale: f32) -> Result<Self> {
        unsafe {
            let factory = factory()?;
            // Software target: nothing to lose on GPU resets, and it idles at zero cost.
            let rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let (dc, dib, old) = surface(w, h)?;

            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |font: PCWSTR, weight, px: f32| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    font,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px * scale,
                    w!(""),
                )?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let label = format(w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.0)?;
            // Windows' own sizes: 14 for what is read first, 12 for what explains it.
            let small = format(w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 12.0)?;
            let glyph = format(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 15.0)?;
            let mark = format(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 10.0)?;
            let left = |weight, px: f32| -> Result<IDWriteTextFormat> {
                let f = format(w!("Segoe UI Variable Text"), weight, px)?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
                let sign = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &sign,
                )?;
                Ok(f)
            };
            let row = left(DWRITE_FONT_WEIGHT_NORMAL, 14.0)?;
            let head = left(DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?;
            let caption = left(DWRITE_FONT_WEIGHT_NORMAL, 12.0)?;
            let big = format(w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0)?;
            let number = format(w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0)?;
            let round_caps = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Self {
                factory,
                round_caps,
                caption,
                big,
                number,
                rt,
                dc,
                dib,
                old,
                w,
                h,
                dw,
                label,
                small,
                glyph,
                mark,
                row,
                head,
            })
        }
    }

    /// Change the width but keep the render target, and with it every loaded bitmap.
    pub fn set_width(&mut self, w: i32) -> Result<()> {
        if w != self.w {
            unsafe {
                let new = surface(w, self.h)?;
                self.free();
                (self.dc, self.dib, self.old) = new;
            }
            self.w = w;
        }
        Ok(())
    }

    unsafe fn free(&mut self) {
        SelectObject(self.dc, self.old);
        let _ = DeleteObject(self.dib.into());
        let _ = DeleteDC(self.dc);
    }

    /// The canvas's own memory: premultiplied BGRA, top row first. Call after `end`.
    pub fn pixels(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            let mut b = BITMAP::default();
            GetObjectW(self.dib.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _));
            std::slice::from_raw_parts_mut(b.bmBits as *mut u8, (self.w * self.h * 4) as usize)
        }
    }

    pub fn bitmap(&self, t: &Tile) -> Option<ID2D1Bitmap> {
        let s = t.size as u32;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            self.rt
                .CreateBitmap(D2D_SIZE_U { width: s, height: s }, Some(t.px.as_ptr() as *const _), s * 4, &props)
                .ok()
        }
    }

    /// A bitmap of any shape from premultiplied BGRA.
    pub fn picture(&self, px: &[u8], w: i32, h: i32) -> Option<ID2D1Bitmap> {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        if px.len() < (w * h * 4) as usize {
            return None;
        }
        unsafe {
            self.rt
                .CreateBitmap(
                    D2D_SIZE_U { width: w as u32, height: h as u32 },
                    Some(px.as_ptr() as *const _),
                    w as u32 * 4,
                    &props,
                )
                .ok()
        }
    }

    fn brush(&self, c: Rgba) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 }, None).ok() }
    }

    pub fn begin(&self) -> Result<()> {
        unsafe {
            self.rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: self.w, bottom: self.h })?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&D2D1_COLOR_F::default()));
        }
        Ok(())
    }

    pub fn round(&self, r: D2D_RECT_F, radius: f32, fill: Rgba, border: Option<Rgba>) {
        unsafe {
            if let Some(b) = self.brush(fill) {
                self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &b);
            }
            if let Some(b) = border.and_then(|c| self.brush(c)) {
                let inset =
                    D2D_RECT_F { left: r.left + 0.5, top: r.top + 0.5, right: r.right - 0.5, bottom: r.bottom - 0.5 };
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: inset, radiusX: radius, radiusY: radius },
                    &b,
                    1.0,
                    None,
                );
            }
        }
    }

    /// A wave of light running clockwise along the inside of a card's edges. `s` is pixels per dip.
    pub fn wave(&self, r: D2D_RECT_F, radius: f32, s: f32, c: Rgba, seconds: f32) {
        let (w, h) = ((r.right - r.left).round() as i32, (r.bottom - r.top).round() as i32);
        if w < 4 || h < 4 {
            return;
        }
        if let Some(b) = self.picture(&wave(w as usize, h as usize, radius, s, c, seconds), w, h) {
            self.image(&b, rect(r.left.round(), r.top.round(), w as f32, h as f32), 1.0);
        }
    }

    pub fn dot(&self, x: f32, y: f32, r: f32, c: Rgba) {
        if let Some(b) = self.brush(c) {
            unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, &b) };
        }
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), width: f32, c: Rgba) {
        if let Some(b) = self.brush(c) {
            let p = |p: (f32, f32)| Vector2 { X: p.0, Y: p.1 };
            unsafe { self.rt.DrawLine(p(from), p(to), &b, width, &self.round_caps) };
        }
    }

    /// Part of a circle, clockwise from the top. `share` 1 is all of it.
    pub fn arc(&self, x: f32, y: f32, r: f32, share: f32, width: f32, c: Rgba) {
        let Some(b) = self.brush(c) else { return };
        if share >= 0.999 {
            let all = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r };
            return unsafe { self.rt.DrawEllipse(&all, &b, width, None) };
        }
        let a = share * std::f32::consts::TAU;
        let end = Vector2 { X: x + r * a.sin(), Y: y - r * a.cos() };
        let _ = self
            .shape(Vector2 { X: x, Y: y - r }, false, |s| unsafe {
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F { width: r, height: r },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if share > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
            })
            .map(|g| unsafe { self.rt.DrawGeometry(&g, &b, width, &self.round_caps) });
    }

    /// A filled shape with slightly rounded corners.
    pub fn poly(&self, points: &[(f32, f32)], rounding: f32, c: Rgba) {
        let Some(b) = self.brush(c) else { return };
        let v: Vec<Vector2> = points.iter().map(|p| Vector2 { X: p.0, Y: p.1 }).collect();
        let _ = self
            .shape(v[0], true, |s| unsafe {
                v[1..].iter().for_each(|p| s.AddLine(*p));
            })
            .map(|g| unsafe {
                self.rt.FillGeometry(&g, &b, None);
                self.rt.DrawGeometry(&g, &b, rounding, &self.round_caps);
            });
    }

    fn shape(&self, start: Vector2, closed: bool, add: impl Fn(&ID2D1GeometrySink)) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let s = g.Open()?;
            s.BeginFigure(start, if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
            add(&s);
            s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            s.Close()?;
            Ok(g)
        }
    }

    pub fn image(&self, b: &ID2D1Bitmap, r: D2D_RECT_F, opacity: f32) {
        unsafe { self.rt.DrawBitmap(b, Some(&r), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    }

    /// Scale what is drawn from here on about a point.
    pub fn zoom(&self, by: f32, x: f32, y: f32) {
        unsafe {
            self.rt.SetTransform(&Matrix3x2 {
                M11: by,
                M12: 0.0,
                M21: 0.0,
                M22: by,
                M31: x * (1.0 - by),
                M32: y * (1.0 - by),
            })
        };
    }

    /// Draw only inside `r` until `unclip`.
    pub fn clip(&self, r: D2D_RECT_F) {
        unsafe { self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn unclip(&self) {
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    pub fn text(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: Rgba) {
        let t: Vec<u16> = s.encode_utf16().collect();
        if let Some(b) = self.brush(c) {
            unsafe { self.rt.DrawText(&t, f, &r, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL) };
        }
    }

    /// Draw something turned clockwise about a point.
    fn turned(&self, x: f32, y: f32, degrees: f32, draw: impl FnOnce()) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let mut before = Matrix3x2::default();
        unsafe {
            self.rt.GetTransform(&mut before);
            self.rt.SetTransform(&Matrix3x2 {
                M11: cos,
                M12: sin,
                M21: -sin,
                M22: cos,
                M31: x - x * cos + y * sin,
                M32: y - x * sin - y * cos,
            });
            draw();
            self.rt.SetTransform(&before);
        }
    }

    /// A solid telephone receiver, lying flat at 0 degrees. `k` is half its length.
    pub fn receiver(&self, x: f32, y: f32, k: f32, degrees: f32, c: Rgba) {
        let Some(b) = self.brush(c) else { return };
        let at = |dx: f32, dy: f32| Vector2 { X: x + dx * k, Y: y + dy * k };
        // One outline, so that it stays even while it fades.
        let g = self.shape(at(-1.0, 0.02), true, |s| unsafe {
            let curve = |a, b, c| s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: a, point2: b, point3: c });
            curve(at(-0.96, -0.62), at(0.96, -0.62), at(1.0, 0.02));
            s.AddLine(at(1.0, 0.24));
            curve(at(1.0, 0.40), at(0.92, 0.46), at(0.78, 0.43));
            s.AddLine(at(0.52, 0.37));
            curve(at(0.40, 0.34), at(0.36, 0.27), at(0.36, 0.16));
            s.AddLine(at(0.36, 0.0));
            curve(at(0.14, -0.08), at(-0.14, -0.08), at(-0.36, 0.0));
            s.AddLine(at(-0.36, 0.16));
            curve(at(-0.36, 0.27), at(-0.40, 0.34), at(-0.52, 0.37));
            s.AddLine(at(-0.78, 0.43));
            curve(at(-0.92, 0.46), at(-1.0, 0.40), at(-1.0, 0.24));
        });
        if let Ok(g) = g {
            self.turned(x, y, degrees, || unsafe { self.rt.FillGeometry(&g, &b, None) });
        }
    }

    /// A solid crescent of radius `k`.
    pub fn moon(&self, x: f32, y: f32, k: f32, c: Rgba) {
        let Some(b) = self.brush(c) else { return };
        let at = |dx: f32, dy: f32| Vector2 { X: x + dx * k, Y: y + dy * k };
        let g = self.shape(at(-0.12, -0.99), true, |s| unsafe {
            let arc = |to, r: f32, sweep, size| {
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: to,
                    size: D2D_SIZE_F { width: r * k, height: r * k },
                    rotationAngle: 0.0,
                    sweepDirection: sweep,
                    arcSize: size,
                })
            };
            arc(at(0.99, 0.12), 1.0, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_LARGE);
            arc(at(-0.12, -0.99), 0.80, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL);
        });
        if let Ok(g) = g {
            unsafe { self.rt.FillGeometry(&g, &b, None) };
        }
    }

    pub fn text_width(&self, s: &str, f: &IDWriteTextFormat) -> f32 {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let mut m = DWRITE_TEXT_METRICS::default();
            if let Ok(l) = self.dw.CreateTextLayout(&t, f, 4000.0, 100.0) {
                let _ = l.GetMetrics(&mut m);
            }
            m.width
        }
    }

    pub fn end(&self) -> Result<()> {
        unsafe { self.rt.EndDraw(None, None) }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        self.present_faded(hwnd, x, y, 255)
    }

    pub fn present_faded(&self, hwnd: HWND, x: i32, y: i32, alpha: u8) -> Result<()> {
        unsafe {
            let _ = GdiFlush();
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { self.free() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wave_runs_clockwise_and_leaves_the_middle_alone() {
        let (w, h) = (375usize, 80usize);
        let at = |t: f32| wave(w, h, 20.0, 1.25, (1.0, 1.0, 1.0, 0.5), t);
        let px = at(0.0);
        assert!(px[(h / 2 * w + w / 2) * 4 + 3] < 4, "the middle");
        assert_eq!(px[3], 0, "outside the corner");
        assert!(px.chunks(4).all(|p| p[..3].iter().all(|v| *v <= p[3])), "premultiplied");
        // The brightest angle moves on, in the direction that is clockwise with y pointing down.
        let crest = |t: f32| {
            (0..360)
                .max_by(|a, b| swell((*a as f32).to_radians(), t).total_cmp(&swell((*b as f32).to_radians(), t)))
                .unwrap()
        };
        let moved = (crest(0.4) + 360 - crest(0.0)) % 360;
        assert!((10..90).contains(&moved), "{moved}");
        // Uneven: one side is much stronger than another at any time.
        for t in 0..20 {
            let all: Vec<f32> = (0..360).map(|a| swell((a as f32).to_radians(), t as f32 * 0.7)).collect();
            let (lo, hi) = (all.iter().cloned().fold(9.0, f32::min), all.iter().cloned().fold(0.0, f32::max));
            assert!(hi > lo * 4.0 && hi <= 1.01, "{lo} {hi}");
        }
    }
}
