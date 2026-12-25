//! Pure geometry: where cards and icons go, how they magnify and what is under the pointer.
//! No Windows calls, so it can be tested. Heights are measured down from the panel's top.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub x: f32,
    pub w: f32,
    pub scale: f32,
}

/// `cells` holds (base width, magnifies?). `amount` fades the effect in and out (0..=1).
/// The point under the cursor stays put while the dock grows around it.
pub fn layout(cells: &[(f32, bool)], width: f32, mouse_x: f32, amount: f32, magnify: f32, radius: f32) -> Vec<Span> {
    let total: f32 = cells.iter().map(|c| c.0).sum();
    let base_start = (width - total) / 2.0;
    let mx = mouse_x.clamp(base_start, base_start + total);

    let mut base_x = base_start;
    let mut grown = 0.0; // magnified width so far
    let mut under_cursor = None;
    let mut out = Vec::with_capacity(cells.len());
    for &(w, magnifies) in cells {
        let d = (mouse_x - (base_x + w / 2.0)).abs();
        let falloff =
            if magnifies && d < radius { 0.5 * (1.0 + (std::f32::consts::PI * d / radius).cos()) } else { 0.0 };
        let scale = 1.0 + amount * (magnify - 1.0) * falloff;
        if under_cursor.is_none() && mx <= base_x + w {
            under_cursor = Some(grown + (mx - base_x) * scale);
        }
        out.push(Span { x: grown, w: w * scale, scale });
        grown += w * scale;
        base_x += w;
    }
    let start = mx - under_cursor.unwrap_or(grown);
    for c in &mut out {
        c.x += start;
    }
    out
}

/// All in dips, for 44 dip icons.
pub use crate::ui::design::{CARD_H, EDGE};
pub const PANEL_H: f32 = CARD_H + 2.0 * EDGE;
pub const ICON: f32 = 44.0;
const CARD_GAP: f32 = crate::ui::design::GAP;
const ROW_PITCH: f32 = 51.0;
const ROW_PAD: f32 = 6.0;
const ROW_FLOOR: f32 = EDGE + 52.0;
const SMALL: f32 = 24.0;
const SMALL_PITCH: f32 = 31.0;
const SMALL_ROW: f32 = 29.0;
const SMALL_PAD: f32 = 7.0;

/// Icons stay in one full-size row up to this many apps.
pub const MAX_ROW_APPS: usize = 5;

pub fn compact(apps: usize) -> bool {
    apps > MAX_ROW_APPS
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// A widget with a card of its own, this wide.
    Card(f32),
    /// Neighbouring icons share a card.
    Icon,
}

/// Where one part ended up: the area that reacts to the pointer, and for icons the size drawn
/// and the height it stands on.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Cell {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub size: f32,
    pub floor: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub x: f32,
    pub w: f32,
    pub cards: Vec<(f32, f32)>,
    pub cells: Vec<Cell>,
}

pub struct Pointer {
    pub x: f32,
    pub amount: f32,
    pub magnify: f32,
}

impl Pointer {
    pub const NONE: Pointer = Pointer { x: 0.0, amount: 0.0, magnify: 1.0 };
}

/// How far from the pointer icons in a row still grow.
pub const REACH: f32 = ROW_PITCH * 2.7;

/// Lay the dock out centred in `width` pixels, at `s` pixels per dip.
pub fn arrange(parts: &[Part], compact: bool, width: f32, s: f32, p: &Pointer) -> Plan {
    // Flatten into one line of pieces; only full-size icons magnify.
    let mut pieces = vec![(EDGE * s, false)];
    let mut starts = vec![]; // per card: first piece, one past its last, index of its first part
    let mut n = 0;
    while n < parts.len() {
        if n > 0 {
            pieces.push((CARD_GAP * s, false));
        }
        let first = pieces.len();
        let part = n;
        match parts[n] {
            Part::Card(w) => {
                pieces.push((w * s, false));
                n += 1;
            }
            Part::Icon => {
                let count = parts[n..].iter().take_while(|p| **p == Part::Icon).count();
                if compact {
                    pieces.push(((count.div_ceil(2) as f32 * SMALL_PITCH + 2.0 * SMALL_PAD) * s, false));
                } else {
                    pieces.push((ROW_PAD * s, false));
                    pieces.extend(std::iter::repeat_n((ROW_PITCH * s, true), count));
                    pieces.push((ROW_PAD * s, false));
                }
                n += count;
            }
        }
        starts.push((first, pieces.len(), part));
    }
    pieces.push((EDGE * s, false));
    let spans = layout(&pieces, width, p.x, p.amount, p.magnify, REACH * s);

    let (head, tail) = (spans[0], spans[spans.len() - 1]);
    let mut plan = Plan { x: head.x, w: tail.x + tail.w - head.x, cards: vec![], cells: vec![] };
    for (first, end, part) in starts {
        let (a, b) = (spans[first], spans[end - 1]);
        plan.cards.push((a.x, b.x + b.w - a.x));
        if let Part::Card(_) = parts[part] {
            plan.cells.push(Cell { x: a.x, y: EDGE * s, w: a.w, h: CARD_H * s, ..Default::default() });
        } else if compact {
            let count = parts[part..].iter().take_while(|p| **p == Part::Icon).count();
            let columns = count.div_ceil(2);
            for i in 0..count {
                let (col, row) = ((i % columns) as f32, (i / columns) as f32);
                plan.cells.push(Cell {
                    x: a.x + (SMALL_PAD + col * SMALL_PITCH) * s,
                    y: (EDGE + row * CARD_H / 2.0) * s,
                    w: SMALL_PITCH * s,
                    h: CARD_H / 2.0 * s,
                    size: SMALL * s,
                    floor: (EDGE + 5.0 + SMALL + row * SMALL_ROW) * s,
                });
            }
        } else {
            for c in &spans[first + 1..end - 1] {
                let (size, floor) = (ICON * c.scale * s, ROW_FLOOR * s);
                let y = (EDGE * s).min(floor - size);
                plan.cells.push(Cell { x: c.x, y, w: c.w, h: (EDGE + CARD_H) * s - y, size, floor });
            }
        }
    }
    plan
}

impl Plan {
    /// The part at a point; `y` counts down from the panel's top.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.cells.iter().position(|c| x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h)
    }
}

/// The music card, in dips from its left edge.
pub const MUSIC_W: f32 = 292.0;
/// Centre and radius of previous, play and next.
pub const MUSIC_BUTTONS: [(f32, f32); 3] = [(199.0, 13.0), (234.0, 16.0), (269.0, 13.0)];

/// The notification card, and its close button: centre and radius.
pub const NOTE_W: f32 = 300.0;
pub const NOTE_CLOSE: (f32, f32) = (277.0, 12.0);
/// A call or an alarm has round buttons this wide, counted from the right edge.
pub const CALL_W: f32 = 300.0;
pub const CALL_BUTTON: f32 = 38.0;
const CALL_PAD: f32 = 13.0;
const CALL_GAP: f32 = 9.0;

/// Left edge of button `n` out of `count`, on a card `w` wide.
pub fn call_button_x(w: f32, n: usize, count: usize) -> f32 {
    w - CALL_PAD - (count - n) as f32 * CALL_BUTTON - (count - n - 1) as f32 * CALL_GAP
}

pub fn call_button(x: f32, y: f32, w: f32, count: usize) -> Option<usize> {
    let r = CALL_BUTTON / 2.0;
    (0..count).find(|n| (x - call_button_x(w, *n, count) - r).hypot(y - CARD_H / 2.0) <= r + 1.5)
}

/// How wide a notification card of `full` width is while it opens or closes, `p` from 0 to 1. It starts out
/// narrower than nothing, to make up for the gap that comes with every card.
pub fn note_width(p: f32, full: f32) -> f32 {
    p * (full + CARD_GAP) - CARD_GAP
}

pub fn note_close(x: f32, y: f32) -> bool {
    (x - NOTE_CLOSE.0).hypot(y - CARD_H / 2.0) <= NOTE_CLOSE.1 + 1.5
}

/// Which button is at `x`, `y` (dips from the card's top left).
pub fn music_button(x: f32, y: f32) -> Option<usize> {
    MUSIC_BUTTONS.iter().position(|(cx, r)| (x - cx).hypot(y - CARD_H / 2.0) <= r + 1.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    const CELLS: [(f32, bool); 6] =
        [(50.0, true), (50.0, true), (50.0, true), (12.0, false), (50.0, true), (90.0, false)];

    fn at(spans: &[Span], x: f32) -> Option<usize> {
        spans.iter().position(|c| x >= c.x && x < c.x + c.w)
    }

    fn dock(apps: usize) -> Vec<Part> {
        let mut p = vec![Part::Card(108.0), Part::Card(190.0)];
        p.extend(vec![Part::Icon; apps + 3]);
        p.extend([Part::Card(66.0), Part::Card(MUSIC_W)]);
        p
    }

    #[test]
    fn five_apps_make_a_row_and_six_a_grid() {
        assert!(!compact(0) && !compact(5) && compact(6));
        let row = arrange(&dock(5), compact(5), 1900.0, 1.25, &Pointer::NONE);
        let grid = arrange(&dock(6), compact(6), 1900.0, 1.25, &Pointer::NONE);
        let floors = |p: &Plan, n: usize| {
            let mut f: Vec<i32> = p.cells[2..2 + n].iter().map(|c| c.floor as i32).collect();
            f.dedup();
            f.len()
        };
        assert_eq!((floors(&row, 8), floors(&grid, 9)), (1, 2));
        assert_eq!(row.cells[2].size, 44.0 * 1.25);
        assert_eq!(grid.cells[2].size, 24.0 * 1.25);
        assert!(grid.w < row.w);
    }

    #[test]
    fn every_part_can_be_hit_and_nothing_overlaps() {
        for apps in 0..30 {
            for amount in [0.0, 0.5, 1.0] {
                let parts = dock(apps);
                let p = arrange(&parts, compact(apps), 3000.0, 1.25, &Pointer { x: 1500.0, amount, magnify: 1.2 });
                assert_eq!(p.cells.len(), parts.len());
                assert_eq!(p.cards.len(), 5);
                for (n, c) in p.cells.iter().enumerate() {
                    assert_eq!(p.hit(c.x + c.w / 2.0, c.y + c.h / 2.0), Some(n), "{apps} apps, part {n}");
                    assert!(c.x >= p.x && c.x + c.w <= p.x + p.w + 0.01);
                    assert!(c.floor <= (EDGE + CARD_H) * 1.25);
                }
            }
        }
    }

    #[test]
    fn grid_rows_split_by_height() {
        let p = arrange(&dock(7), true, 1900.0, 1.0, &Pointer::NONE); // ten icons: five columns
        let x = p.cells[2].x + 5.0;
        assert_eq!(p.hit(x, EDGE + 10.0), Some(2));
        assert_eq!(p.hit(x, EDGE + CARD_H - 10.0), Some(7));
        assert_eq!(p.hit(x, 2.0), None);
        // An odd count leaves the last place empty.
        let p = arrange(&dock(6), true, 1900.0, 1.0, &Pointer::NONE);
        let last = p.cells[2 + 4];
        assert_eq!(p.hit(last.x + 5.0, EDGE + 10.0), Some(6));
        assert_eq!(p.hit(last.x + 5.0, EDGE + CARD_H - 10.0), None);
    }

    #[test]
    fn plan_is_centred_at_rest() {
        let p = arrange(&dock(4), false, 1900.0, 1.25, &Pointer::NONE);
        assert!((p.x + p.w / 2.0 - 950.0).abs() < 0.01);
    }

    #[test]
    fn notification_card_grows_from_nothing_at_the_right() {
        let w = |parts: &[Part]| arrange(parts, false, 1900.0, 1.25, &Pointer::NONE).w;
        let mut parts = dock(4);
        let before = w(&parts);
        parts.push(Part::Card(note_width(0.0, NOTE_W)));
        assert!((w(&parts) - before).abs() < 0.01);
        let p = arrange(&parts, false, 1900.0, 1.25, &Pointer::NONE);
        assert!((0..1900).all(|x| p.hit(x as f32, EDGE + 20.0) != Some(parts.len() - 1)));
        *parts.last_mut().unwrap() = Part::Card(note_width(1.0, NOTE_W));
        let p = arrange(&parts, false, 1900.0, 1.25, &Pointer::NONE);
        let last = p.cells[parts.len() - 1];
        assert!((last.w - NOTE_W * 1.25).abs() < 0.01 && p.cells.iter().all(|c| c.x <= last.x));
        assert!(note_close(NOTE_CLOSE.0, CARD_H / 2.0) && !note_close(200.0, CARD_H / 2.0));
        assert!(NOTE_CLOSE.0 + NOTE_CLOSE.1 < NOTE_W);
        let mid =
            |n, count| call_button(call_button_x(CALL_W, n, count) + CALL_BUTTON / 2.0, CARD_H / 2.0, CALL_W, count);
        assert_eq!((mid(0, 1), mid(0, 2), mid(1, 2)), (Some(0), Some(0), Some(1)));
        assert_eq!((call_button(100.0, 32.0, CALL_W, 2), call_button(CALL_W - 40.0, 2.0, CALL_W, 2)), (None, None));
    }

    #[test]
    fn music_buttons_do_not_overlap_the_title() {
        let mid = CARD_H / 2.0;
        assert_eq!(music_button(199.0, mid), Some(0));
        assert_eq!(music_button(234.0, mid), Some(1));
        assert_eq!(music_button(269.0, mid), Some(2));
        assert_eq!(music_button(30.0, mid), None);
        assert_eq!(music_button(199.0, 2.0), None);
        assert!(MUSIC_BUTTONS[2].0 + MUSIC_BUTTONS[2].1 < MUSIC_W);
    }

    #[test]
    fn at_rest_is_centred_and_unscaled() {
        let c = layout(&CELLS, 1000.0, 400.0, 0.0, 1.6, 130.0);
        assert!((c[0].x - (1000.0 - 302.0) / 2.0).abs() < 0.01);
        assert!(c.iter().all(|c| c.scale == 1.0));
    }

    #[test]
    fn hovered_icon_is_largest_and_fixed_cells_do_not_grow() {
        let c = layout(&CELLS, 1000.0, 349.0 + 75.0, 1.0, 1.6, 130.0);
        assert!((c[1].scale - 1.6).abs() < 0.01);
        assert!(c[0].scale < 1.6 && c[2].scale < 1.6);
        assert_eq!(c[3].scale, 1.0);
        assert_eq!(c[5].scale, 1.0);
    }

    #[test]
    fn cursor_stays_over_the_same_icon_at_every_amount() {
        for px in 0..302 {
            let mx = 349.0 + px as f32 + 0.5;
            let rest = at(&layout(&CELLS, 1000.0, mx, 0.0, 1.6, 130.0), mx);
            for step in 1..=10 {
                let c = layout(&CELLS, 1000.0, mx, step as f32 / 10.0, 1.6, 130.0);
                assert_eq!(at(&c, mx), rest, "x={mx} step={step}");
            }
        }
    }

    #[test]
    fn cells_stay_contiguous() {
        let c = layout(&CELLS, 1000.0, 500.0, 0.7, 1.6, 130.0);
        for p in c.windows(2) {
            assert!((p[0].x + p[0].w - p[1].x).abs() < 0.01);
        }
    }

    #[test]
    fn empty_is_fine() {
        assert!(layout(&[], 1000.0, 5.0, 1.0, 1.6, 100.0).is_empty());
    }
}
