//! Turns shell icons into macOS-style rounded tiles (premultiplied BGRA).

use windows::core::Interface;
use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

pub struct Tile {
    pub size: usize,
    pub px: Vec<u8>,
}

struct Raw {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// `name` is anything the shell can parse: a path, a .lnk, `shell:AppsFolder\<id>`...
fn shell_icon(name: &str, size: usize) -> Option<Raw> {
    unsafe { item_icon(&SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?, size) }
}

fn item_icon(item: &IShellItem, size: usize) -> Option<Raw> {
    unsafe {
        let f: IShellItemImageFactory = item.cast().ok()?;
        let s = SIZE { cx: size as i32, cy: size as i32 };
        let bmp = f.GetImage(s, SIIGBF_ICONONLY).ok()?;
        let raw = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        raw
    }
}

unsafe fn read_bitmap(bmp: HBITMAP) -> Option<Raw> {
    let mut b = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _)) == 0 {
        return None;
    }
    let (w, h) = (b.bmWidth as usize, b.bmHeight.unsigned_abs() as usize);
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        biHeight: -(h as i32),
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut px = vec![0u8; w * h * 4];
    let dc = GetDC(None);
    let n = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if n == 0 {
        return None;
    }
    normalise(&mut px);
    Some(Raw { w, h, px })
}

/// Old icons carry no alpha at all, and some carry straight alpha. Make both premultiplied.
fn normalise(px: &mut [u8]) {
    if px.chunks_exact(4).all(|p| p[3] == 0) {
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    if px.chunks_exact(4).any(|p| p[..3].iter().any(|c| *c > p[3])) {
        for p in px.chunks_exact_mut(4) {
            for i in 0..3 {
                p[i] = (p[i] as u32 * p[3] as u32 / 255) as u8;
            }
        }
    }
}

/// A picture file (PNG, JPEG...) cropped to a square of `size` pixels.
pub fn photo(file: &[u8], size: usize) -> Option<Tile> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let s = wic.CreateStream().ok()?;
        s.InitializeFromMemory(file).ok()?;
        let d = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let f = d.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        f.GetSize(&mut w, &mut h).ok()?;
        if size == 0 || !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        let (short, n) = (w.min(h), size as u32);
        let (w, h) = ((w * n / short).max(n), (h * n / short).max(n));
        let c = wic.CreateFormatConverter().ok()?;
        let to = &GUID_WICPixelFormat32bppPBGRA;
        c.Initialize(&f, to, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let s = wic.CreateBitmapScaler().ok()?;
        s.Initialize(&c, w, h, WICBitmapInterpolationModeFant).ok()?;
        let mut px = vec![0u8; size * size * 4];
        let part = WICRect { X: ((w - n) / 2) as i32, Y: ((h - n) / 2) as i32, Width: n as i32, Height: n as i32 };
        s.CopyPixels(&part, n * 4, &mut px).ok()?;
        Some(Tile { size, px })
    }
}

/// Cut a picture to a circle.
pub fn circle(mut t: Tile) -> Tile {
    let half = t.size as f32 / 2.0;
    for (n, p) in t.px.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((n % t.size) as f32 + 0.5 - half, (n / t.size) as f32 + 0.5 - half);
        let a = (half + 0.5 - x.hypot(y)).clamp(0.0, 1.0);
        p.iter_mut().for_each(|c| *c = (*c as f32 * a) as u8);
    }
    t
}

/// Round off a full-bleed picture.
pub fn rounded(mut t: Tile) -> Tile {
    for y in 0..t.size {
        for x in 0..t.size {
            let a = squircle(x, y, t.size);
            t.px[(y * t.size + x) * 4..][..4].iter_mut().for_each(|c| *c = (*c as f32 * a) as u8);
        }
    }
    t
}

/// Coverage (0..=1) of the Apple-like "squircle" at a pixel, with 4x4 antialiasing.
fn squircle(x: usize, y: usize, size: usize) -> f32 {
    let half = size as f32 / 2.0;
    let mut n = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let u = ((x as f32 + (sx as f32 + 0.5) / 4.0) - half).abs() / half;
            let v = ((y as f32 + (sy as f32 + 0.5) / 4.0) - half).abs() / half;
            if u.powi(5) + v.powi(5) <= 1.0 {
                n += 1;
            }
        }
    }
    n as f32 / 16.0
}

/// (share of the image that is opaque, brightness of the opaque part)
fn stats(r: &Raw) -> (f32, f32) {
    let (mut opaque, mut lum) = (0u32, 0.0f32);
    for p in r.px.chunks_exact(4).filter(|p| p[3] > 200) {
        opaque += 1;
        lum += (0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32) / 255.0;
    }
    (opaque as f32 / (r.w * r.h).max(1) as f32, if opaque > 0 { lum / opaque as f32 } else { 0.5 })
}

fn plate(size: usize, top: [f32; 3], bottom: [f32; 3]) -> Tile {
    let mut px = vec![0u8; size * size * 4];
    for y in 0..size {
        let t = y as f32 / size as f32;
        for x in 0..size {
            let a = squircle(x, y, size);
            let p = &mut px[(y * size + x) * 4..][..4];
            for i in 0..3 {
                p[i] = ((top[i] + (bottom[i] - top[i]) * t) * a) as u8;
            }
            p[3] = (255.0 * a) as u8;
        }
    }
    Tile { size, px }
}

fn draw_centred(t: &mut Tile, r: &Raw) {
    let (ox, oy) = ((t.size as i32 - r.w as i32) / 2, (t.size as i32 - r.h as i32) / 2);
    for y in 0..r.h {
        for x in 0..r.w {
            let (tx, ty) = (x as i32 + ox, y as i32 + oy);
            if tx < 0 || ty < 0 || tx >= t.size as i32 || ty >= t.size as i32 {
                continue;
            }
            let s = &r.px[(y * r.w + x) * 4..][..4];
            let d = &mut t.px[(ty as usize * t.size + tx as usize) * 4..][..4];
            let keep = 255 - s[3] as u32;
            for i in 0..4 {
                d[i] = (s[i] as u32 + d[i] as u32 * keep / 255).min(255) as u8;
            }
        }
    }
}

pub fn app_tile(name: &str, size: usize) -> Option<Tile> {
    let full = shell_icon(name, size)?;
    let (cover, lum) = stats(&full);
    if cover > 0.93 && full.w == size && full.h == size {
        // Already a full-bleed square: just round it off.
        return Some(rounded(Tile { size, px: full.px }));
    }
    // White-on-transparent glyphs would vanish on a light plate.
    let mut t = if lum > 0.85 {
        plate(size, [70.0, 64.0, 62.0], [38.0, 34.0, 32.0])
    } else {
        plate(size, [255.0; 3], [232.0, 226.0, 224.0])
    };
    let inner = shell_icon(name, size * 74 / 100).unwrap_or(full);
    draw_centred(&mut t, &inner);
    Some(t)
}

pub fn from_item(item: &IShellItem, size: usize) -> Option<Tile> {
    item_icon(item, size).map(|r| bare(r, size))
}

/// Icon number `index` of an .exe, .dll or .ico.
pub fn from_file(path: &str, index: i32, size: usize) -> Option<Tile> {
    if path.is_empty() || path.starts_with('@') {
        return None;
    }
    unsafe {
        let mut icon = HICON::default();
        if SHDefExtractIconW(&HSTRING::from(path), index, 0, Some(&mut icon), None, size as u32).0 != 0
            || icon.is_invalid()
        {
            return None;
        }
        let mut info = ICONINFO::default();
        let raw = GetIconInfo(icon, &mut info).ok().and_then(|_| {
            let r = read_bitmap(info.hbmColor);
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            r
        });
        let _ = DestroyIcon(icon);
        raw.map(|r| bare(r, size))
    }
}

/// An icon with no plate, for the bin and menus.
pub fn bare_tile(name: &str, size: usize) -> Option<Tile> {
    shell_icon(name, size).map(|r| bare(r, size))
}

fn bare(raw: Raw, size: usize) -> Tile {
    let mut t = Tile { size, px: vec![0; size * size * 4] };
    draw_centred(&mut t, &raw);
    t
}

/// Quick Settings: a grid of four switches, two of them on, on a dark plate.
pub fn switches_tile(size: usize) -> Tile {
    const ON: [f32; 3] = [255.0, 176.0, 64.0];
    const OFF: [f32; 3] = [150.0, 143.0, 140.0];
    let mut t = plate(size, [84.0, 76.0, 72.0], [46.0, 41.0, 39.0]);
    grid(&mut t, 2, 0.265, 0.085, &[ON, OFF, OFF, ON]);
    t
}

/// Launchpad look-alike: a grid of coloured squares on a light plate.
pub fn launchpad_tile(size: usize) -> Tile {
    const COLORS: [[f32; 3]; 9] = [
        [59.0, 69.0, 255.0],
        [10.0, 159.0, 255.0],
        [10.0, 204.0, 255.0],
        [75.0, 209.0, 48.0],
        [255.0, 210.0, 100.0],
        [255.0, 132.0, 10.0],
        [230.0, 92.0, 94.0],
        [242.0, 90.0, 191.0],
        [147.0, 142.0, 142.0],
    ];
    let mut t = plate(size, [252.0, 248.0, 246.0], [226.0, 218.0, 214.0]);
    grid(&mut t, 3, 0.17, 0.065, &COLORS);
    t
}

/// Rounded squares in `side` columns, sized as shares of the tile. Colours are BGR.
fn grid(t: &mut Tile, side: usize, cell: f32, gap: f32, colors: &[[f32; 3]]) {
    let s = t.size as f32;
    let (cell, gap) = (s * cell, s * gap);
    let origin = (s - cell * side as f32 - gap * (side - 1) as f32) / 2.0;
    let n = cell.round() as usize;
    for (i, c) in colors.iter().enumerate() {
        let x0 = (origin + (i % side) as f32 * (cell + gap)).round() as usize;
        let y0 = (origin + (i / side) as f32 * (cell + gap)).round() as usize;
        for y in 0..n {
            for x in 0..n {
                let a = squircle(x, y, n);
                let d = &mut t.px[((y0 + y) * t.size + x0 + x) * 4..][..4];
                for k in 0..3 {
                    d[k] = (c[k] * a + d[k] as f32 * (1.0 - a)) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squircle_fills_centre_and_cuts_corners() {
        assert_eq!(squircle(32, 32, 64), 1.0);
        assert_eq!(squircle(0, 0, 64), 0.0);
    }

    #[test]
    fn normalise_handles_missing_and_straight_alpha() {
        let mut a = vec![10, 20, 30, 0];
        normalise(&mut a);
        assert_eq!(a, [10, 20, 30, 255]);
        let mut b = vec![255, 255, 255, 128];
        normalise(&mut b);
        assert_eq!(b, [128, 128, 128, 128]);
    }

    #[test]
    fn tiles_are_premultiplied() {
        for p in launchpad_tile(88).px.chunks_exact(4) {
            assert!(p[..3].iter().all(|c| *c <= p[3]));
        }
    }
}
