//! Where everything goes: pure geometry in dips, measured from the menu's corner.

use super::*;

pub(super) const W: f32 = 620.0;
pub(super) const TALL: f32 = 604.0;
/// A card with one line in it: the search box, the user and the power button.
pub(super) const LINE_H: f32 = 48.0;
pub(super) const SEARCH: Box4 = [ds::EDGE, ds::EDGE, W - 2.0 * ds::EDGE, LINE_H];
pub(super) const BODY_Y: f32 = ds::EDGE + LINE_H + ds::GAP;
/// From the end of the page's cards to the end of the panel.
pub(super) const FOOT_H: f32 = ds::GAP + LINE_H + ds::EDGE;
/// Where things in the page's cards begin.
pub(super) const PAD: f32 = ds::EDGE + 9.0;
pub(super) const COLS: usize = 6;
pub(super) const CELL: (f32, f32) = ((W - 2.0 * PAD) / COLS as f32, 92.0);
pub(super) const TILE: f32 = 46.0;
pub(super) const RECENT: (f32, f32) = ((W - 2.0 * PAD) / 3.0, 50.0);
pub(super) const LIST_COLS: usize = 3;
pub(super) const LIST: (f32, f32) = ((W - 2.0 * PAD - 26.0) / LIST_COLS as f32, 44.0);
pub(super) const LETTER_H: f32 = 32.0;
pub(super) const HEAD_H: f32 = 40.0;
pub(super) const BEST_H: f32 = 66.0;
pub(super) const HIT_H: f32 = 39.0;
pub(super) const POWER_ROW: f32 = 38.0;
pub(super) const POWER_W: f32 = 214.0;

pub(super) type Box4 = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Page {
    Home,
    All,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    Input,
    Clear,
    AllApps,
    Back,
    Letter(usize),
    Pin(usize),
    Recent(usize),
    App(usize),
    Hit(usize),
    User,
    Power,
    /// A row of the power menu.
    Off(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Power {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

pub(super) const POWER: [(Power, &str, char, &str); 5] = [
    (Power::Lock, "Lock", '\u{E72E}', ""),
    (Power::Sleep, "Sleep", '\u{E708}', ""),
    (Power::SignOut, "Sign out", '\u{F3B1}', "Click again to sign out"),
    (Power::Restart, "Restart", '\u{E777}', "Click again to restart"),
    (Power::ShutDown, "Shut down", '\u{E7E8}', "Click again to shut down"),
];

/// What is on a page, as far as the layout cares.
#[derive(Clone, Default, Debug)]
pub(super) struct Shape {
    pub(super) pins: usize,
    pub(super) recent: usize,
    /// Letter and number of apps, in order.
    pub(super) groups: Vec<(char, usize)>,
    /// Section title to start with, for each search result.
    pub(super) hits: Vec<Option<&'static str>>,
}

pub(super) struct Body {
    pub(super) spots: Vec<(Spot, Box4)>,
    pub(super) titles: Vec<(String, f32)>,
    /// Cards that scroll along: top and height.
    pub(super) cards: Vec<(f32, f32)>,
    pub(super) height: f32,
}

pub(super) fn inside(b: Box4, x: f32, y: f32) -> bool {
    x >= b[0] && x < b[0] + b[2] && y >= b[1] && y < b[1] + b[3]
}

/// A page's scrolling part. `y` counts from its top.
pub(super) fn body(page: Page, s: &Shape) -> Body {
    let (mut spots, mut titles, mut cards) = (vec![], vec![], vec![]);
    let mut y = 0.0;
    match page {
        Page::Home => {
            titles.push(("Pinned".to_string(), y));
            spots.push((Spot::AllApps, [W - PAD - 90.0, y + 7.0, 90.0, 28.0]));
            y += HEAD_H;
            for n in 0..s.pins {
                spots.push((
                    Spot::Pin(n),
                    [PAD + (n % COLS) as f32 * CELL.0, y + (n / COLS) as f32 * CELL.1, CELL.0, CELL.1],
                ));
            }
            y += s.pins.div_ceil(COLS).max(1) as f32 * CELL.1 + 4.0;
            cards.push((0.0, y));
            if s.recent > 0 {
                y += ds::GAP;
                let top = y;
                titles.push(("Recent".to_string(), y));
                y += HEAD_H;
                for n in 0..s.recent {
                    spots.push((
                        Spot::Recent(n),
                        [PAD + (n % 3) as f32 * RECENT.0, y + (n / 3) as f32 * RECENT.1, RECENT.0, RECENT.1],
                    ));
                }
                y += s.recent.div_ceil(3) as f32 * RECENT.1 + 7.0;
                cards.push((top, y - top));
            }
        }
        Page::All => {
            let mut n = 0;
            for (letter, count) in &s.groups {
                titles.push((letter.to_string(), y));
                y += LETTER_H;
                for k in 0..*count {
                    spots.push((
                        Spot::App(n),
                        [PAD + (k % LIST_COLS) as f32 * LIST.0, y + (k / LIST_COLS) as f32 * LIST.1, LIST.0, LIST.1],
                    ));
                    n += 1;
                }
                y += count.div_ceil(LIST_COLS) as f32 * LIST.1 + 6.0;
            }
        }
        Page::Search => {
            for (n, title) in s.hits.iter().enumerate() {
                if let Some(t) = title {
                    titles.push((t.to_string(), y));
                    y += 28.0;
                }
                let h = if n == 0 && s.hits.len() > 1 { BEST_H } else { HIT_H };
                spots.push((Spot::Hit(n), [PAD, y, W - 2.0 * PAD, h]));
                y += h + 2.0;
            }
        }
    }
    Body { spots, titles, cards, height: y + if page == Page::All { 8.0 } else { 0.0 } }
}

/// Where the scrolling part shows.
pub(super) fn view(page: Page, h: f32) -> Box4 {
    let end = h - FOOT_H;
    let (top, end) = match page {
        Page::Home => (BODY_Y, end),
        Page::All => (BODY_Y + 46.0, end - ds::INSET),
        Page::Search => (BODY_Y + ds::INSET, end - ds::INSET),
    };
    [0.0, top, W, end - top]
}

pub(super) fn strip(n: usize, count: usize, h: f32) -> Box4 {
    let v = view(Page::All, h);
    let step = (v[3] / count.max(1) as f32).min(18.0);
    [W - PAD - 18.0, v[1] + (v[3] - step * count as f32) / 2.0 + n as f32 * step, 24.0, step]
}

/// The two cards at the bottom.
pub(super) fn user_card(h: f32) -> Box4 {
    [ds::EDGE, h - ds::EDGE - LINE_H, W - 2.0 * ds::EDGE - ds::GAP - LINE_H, LINE_H]
}
pub(super) fn power_card(h: f32) -> Box4 {
    [W - ds::EDGE - LINE_H, h - ds::EDGE - LINE_H, LINE_H, LINE_H]
}

pub(super) fn power_box(h: f32) -> Box4 {
    let tall = POWER.len() as f32 * POWER_ROW + 2.0 * ds::INSET;
    [W - ds::EDGE - POWER_W, h - FOOT_H - tall, POWER_W, tall]
}

/// What does not scroll, later ones on top.
pub(super) fn fixed(page: Page, s: &Shape, h: f32, typed: bool, power: bool) -> Vec<(Spot, Box4)> {
    let mut z = vec![(Spot::Input, SEARCH)];
    if typed {
        z.push((Spot::Clear, [SEARCH[0] + SEARCH[2] - 38.0, SEARCH[1] + 10.0, 28.0, 28.0]));
    }
    if page == Page::All {
        z.push((Spot::Back, [ds::EDGE + 10.0, BODY_Y + 10.0, 28.0, 28.0]));
        z.extend((0..s.groups.len()).map(|n| (Spot::Letter(n), strip(n, s.groups.len(), h))));
    }
    z.push((Spot::User, user_card(h)));
    z.push((Spot::Power, power_card(h)));
    if power {
        let b = power_box(h);
        z.extend((0..POWER.len()).map(|n| {
            (
                Spot::Off(n),
                [b[0] + ds::INSET, b[1] + ds::INSET + n as f32 * POWER_ROW, b[2] - 2.0 * ds::INSET, POWER_ROW],
            )
        }));
    }
    z
}

pub(super) fn middle(b: Box4) -> (f32, f32) {
    (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0)
}

/// The spot an arrow key leads to from `from`: the nearest row that way, then the nearest in it.
pub(super) fn step(z: &[(Spot, Box4)], from: Spot, key: VIRTUAL_KEY) -> Option<Spot> {
    let at = z.iter().position(|s| s.0 == from)?;
    let (x, y) = middle(z[at].1);
    match key {
        VK_LEFT => at.checked_sub(1).map(|n| z[n].0),
        VK_RIGHT => z.get(at + 1).map(|s| s.0),
        _ => {
            let down = key == VK_DOWN;
            let gap = |b: Box4| if down { middle(b).1 - y } else { y - middle(b).1 };
            let row = z.iter().map(|s| gap(s.1)).filter(|g| *g > 8.0).min_by(f32::total_cmp)?;
            z.iter()
                .filter(|s| (gap(s.1) - row).abs() < 8.0)
                .min_by(|a, b| (middle(a.1).0 - x).abs().total_cmp(&(middle(b.1).0 - x).abs()))
                .map(|s| s.0)
        }
    }
}
