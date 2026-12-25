//! The look shared by the dock, Quick Settings, the Start menu and the menus.
//!
//! The dock is the reference. Its rules, which everything here follows:
//!
//! 1. A near-black shell holds cards, and everything sits in a card. Nothing lies on the shell
//!    itself, and there are no divider lines: the gap between two cards is the divider.
//! 2. Corners share a centre: shell 23, cards 16 (7 further in), what lies in a card 11 (5 in).
//! 3. It is black and white. What is on, chosen or primary is solid ink with paper on it. Colour
//!    comes only from app icons and from states: green for live, amber for a problem, red for danger.
//! 4. Buttons are round: circles for symbols, pills for words. Levels are thin plain bars.
//! 5. One line of text leads and one, smaller and dimmer, explains. No third. They are 14 and 12,
//!    the sizes Windows uses, and panels grow with Windows' display scale and text size.
//! 6. A card that is ringing is a card like any other, with a faint light running along its edges: live green
//!    for a call, plain ink for an alarm.

use crate::ui::render::{rect, Canvas, Rgba};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

// Space, in dips.
pub const EDGE: f32 = 7.0; // shell to cards
pub const GAP: f32 = 6.0; // card to card
pub const INSET: f32 = 5.0; // card to what lies in it
pub const CARD_H: f32 = 64.0; // a card with a widget in it

// Corners.
pub const SHELL_R: f32 = 23.0;
pub const CARD_R: f32 = SHELL_R - EDGE;
pub const INNER_R: f32 = CARD_R - INSET;

// Strength of ink: for text, then for surfaces.
pub const QUIET: f32 = 0.6;
pub const FAINT: f32 = 0.42;
pub const HOVER: f32 = 0.08;
pub const BUTTON: f32 = 0.11;
pub const BUTTON_HOT: f32 = 0.24;
pub const TRACK: f32 = 0.16;
pub const LEVEL: f32 = 0.75;
pub const RING: f32 = 0.6; // keyboard focus

// States.
pub const LIVE: Rgba = (0.19, 0.82, 0.35, 1.0);
pub const DANGER: Rgba = (1.0, 0.27, 0.23, 1.0);

/// Strength of the light on a card that is ringing.
pub const GLOW: f32 = 0.42;

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub panel: Rgba,
    pub border: Rgba,
    pub ink: Rgba,
    pub card: Rgba,
    pub card_edge: Rgba,
    /// What floats above a panel: name labels and menus.
    pub pop: Rgba,
}

impl Look {
    pub fn is_dark(&self) -> bool {
        self.ink.0 > 0.5
    }
    /// What is written on solid ink.
    pub fn paper(&self) -> Rgba {
        if self.is_dark() {
            (0.07, 0.07, 0.07, 1.0)
        } else {
            (1.0, 1.0, 1.0, 1.0)
        }
    }
    /// Live, for text.
    pub fn live_text(&self) -> Rgba {
        if self.is_dark() {
            LIVE
        } else {
            (0.05, 0.46, 0.18, 1.0)
        }
    }
    /// A problem, dark enough to read on a light card.
    pub fn amber(&self) -> Rgba {
        if self.is_dark() {
            (1.0, 0.70, 0.36, 1.0)
        } else {
            (0.72, 0.34, 0.02, 1.0)
        }
    }
}

/// Draws the shared parts. Rectangles are in pixels; `a` fades everything.
pub struct Brush<'a> {
    pub c: &'a Canvas,
    pub s: f32,
    pub look: &'a Look,
    pub a: f32,
}

impl Brush<'_> {
    pub fn fade(&self, c: Rgba) -> Rgba {
        (c.0, c.1, c.2, c.3 * self.a)
    }
    pub fn ink(&self, a: f32) -> Rgba {
        let i = self.look.ink;
        self.fade((i.0, i.1, i.2, i.3 * a))
    }

    pub fn shell(&self, r: D2D_RECT_F) {
        self.c.round(r, SHELL_R * self.s, self.fade(self.look.panel), Some(self.fade(self.look.border)));
    }

    /// For what opens above other windows: barely there, and only below.
    pub fn shadow(&self, r: D2D_RECT_F, radius: f32) {
        let s = self.s;
        for n in 1..=5 {
            let g = n as f32 * 1.5 * s;
            let (x, y) = (r.left + 3.0 * s - g * 0.6, r.top + 20.0 * s);
            self.c.round(
                rect(x, y, r.right - r.left - 6.0 * s + g * 1.2, r.bottom + g - y),
                (radius - 2.0) * s + g,
                (0.0, 0.0, 0.0, 0.014 * self.a),
                None,
            );
        }
    }

    /// `hot` is how strongly the pointer is on it, 0 to 1.
    pub fn card(&self, r: D2D_RECT_F, hot: f32, ring: bool) {
        self.c.round(r, CARD_R * self.s, self.fade(self.look.card), Some(self.fade(self.look.card_edge)));
        self.mark(r, CARD_R, hot, ring);
    }

    /// Highlight for something in a card.
    pub fn mark(&self, r: D2D_RECT_F, radius: f32, hot: f32, ring: bool) {
        if hot > 0.0 || ring {
            self.c.round(r, radius * self.s, self.ink(HOVER * hot), ring.then(|| self.ink(RING)));
        }
    }

    /// A round button. `on` fills it with ink, from the middle out.
    pub fn circle(&self, x: f32, y: f32, r: f32, glyph: char, on: f32, hot: f32, dim: f32) {
        let (c, s) = (self.c, self.s);
        c.dot(x, y, r * s, self.ink((BUTTON + (BUTTON_HOT - BUTTON) * hot) * dim));
        if on > 0.0 {
            let i = self.look.ink;
            c.dot(x, y, r * (0.55 + 0.45 * on) * s, self.fade((i.0, i.1, i.2, on * (1.0 - 0.14 * hot))));
        }
        let (i, p) = (self.look.ink, self.look.paper());
        let mix = |a: f32, b: f32| a + (b - a) * on;
        c.text(
            &glyph.to_string(),
            &c.glyph,
            rect(x - r * s, y - r * s, r * 2.0 * s, r * 2.0 * s),
            self.fade((mix(i.0, p.0), mix(i.1, p.1), mix(i.2, p.2), mix(0.95 * dim, 1.0))),
        );
    }

    /// A word on a pill. The primary one of a pair is solid.
    pub fn pill(&self, r: D2D_RECT_F, text: &str, primary: bool, hot: f32, ring: bool, ink: Option<Rgba>) {
        let half = (r.bottom - r.top) / 2.0;
        let fill =
            if primary { self.ink(0.95 - 0.12 * hot) } else { self.ink(BUTTON + (BUTTON_HOT - BUTTON) * hot * 0.7) };
        self.c.round(r, half, fill, ring.then(|| self.ink(RING)));
        self.c.text(
            text,
            &self.c.small,
            r,
            ink.unwrap_or(if primary { self.fade(self.look.paper()) } else { self.ink(0.95) }),
        );
    }

    /// A level. It has no handle: it grows a little under the pointer instead.
    pub fn bar(&self, x: f32, mid: f32, w: f32, share: Option<f32>, busy: f32, strength: f32) {
        let h = (4.0 + 4.0 * busy) * self.s;
        self.c.round(rect(x, mid - h / 2.0, w, h), h / 2.0, self.ink(TRACK), None);
        if let Some(p) = share.filter(|p| *p > 0.0) {
            self.c.round(
                rect(x, mid - h / 2.0, (w * p).max(h), h),
                h / 2.0,
                self.ink((LEVEL + (1.0 - LEVEL) * busy) * strength),
                None,
            );
        }
    }

    /// The dock's battery ring, at any size.
    pub fn battery(&self, x: f32, y: f32, r: f32, width: f32, percent: u8, plugged: bool) {
        self.c.arc(x, y, r * self.s, 1.0, width * self.s, self.ink(0.13));
        self.c.arc(
            x,
            y,
            r * self.s,
            percent.max(1) as f32 / 100.0,
            width * self.s,
            self.fade(battery_color(percent, plugged)),
        );
    }
}

pub fn battery_color(percent: u8, plugged: bool) -> Rgba {
    if percent <= 20 && !plugged {
        DANGER
    } else {
        LIVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_share_their_centres() {
        assert_eq!((SHELL_R - EDGE, CARD_R - INSET), (CARD_R, INNER_R));
        assert_eq!((crate::dock::layout::EDGE, crate::dock::layout::CARD_H), (EDGE, CARD_H));
    }

    /// WCAG contrast of the text levels on a card, in both themes.
    #[test]
    fn text_is_readable_on_cards() {
        let over = |top: Rgba, under: [f32; 3]| {
            [top.0, top.1, top.2].iter().zip(under).map(|(t, u)| t * top.3 + u * (1.0 - top.3)).collect::<Vec<_>>()
        };
        let light = |c: &[f32]| {
            let l = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
        };
        for bright in [false, true] {
            let l = crate::ui::theme::look_of(&crate::ui::theme::theme_for(bright));
            let card = over(l.card, [l.panel.0, l.panel.1, l.panel.2]);
            let card = [card[0], card[1], card[2]];
            let contrast = |c: Rgba| {
                let (a, b) = (light(&over(c, card)), light(&card));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            let i = l.ink;
            assert!(
                contrast(i) > 12.0
                    && contrast((i.0, i.1, i.2, QUIET)) > 4.5
                    && contrast(l.amber()) > 4.5
                    && contrast(l.live_text()) > 4.5,
                "{bright}: {} {} {}",
                contrast(i),
                contrast((i.0, i.1, i.2, QUIET)),
                contrast(l.amber())
            );
        }
    }
}
