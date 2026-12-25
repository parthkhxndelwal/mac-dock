//! Drawing the menu.

use super::*;

impl Panel {
    pub(super) fn at(&self, p: Pen, b: Box4) -> D2D_RECT_F {
        let s = self.place.scale;
        rect((b[0] + EDGE + p.x) * s, (b[1] + EDGE + p.y) * s, b[2] * s, b[3] * s)
    }

    pub(super) fn brush(&self, a: f32) -> Brush<'_> {
        Brush { c: &self.canvas, s: self.place.scale, look: &self.place.look, a }
    }

    pub(super) fn ink(&self, a: f32) -> Rgba {
        self.brush(1.0).ink(a)
    }

    /// A round button in the middle of its box.
    pub(super) fn circle(&self, p: Pen, s: Spot, b: Box4, glyph: char) {
        let r = self.at(p, b);
        let hot = if self.cur == Some(s) { self.glow.1 } else { 0.0 };
        self.brush(p.a).circle((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, b[2] / 2.0, glyph, 0.0, hot, 1.0);
    }

    pub(super) fn icon(&self, p: Pen, a: &Entry, x: f32, y: f32, size: f32) {
        let s = self.place.scale;
        let mut r = self.at(p, [x, y, size, size]);
        let bitmap = a.icon.as_ref().and_then(|t| {
            let mark = Arc::as_ptr(t) as usize;
            let mut all = self.icons.borrow_mut();
            if all.get(&a.id).is_none_or(|b| b.0 != mark) {
                all.insert(a.id.clone(), (mark, self.canvas.bitmap(t)?));
            }
            all.get(&a.id).map(|b| b.1.clone())
        });
        match bitmap {
            Some(b) => {
                if p.x == 0.0 && p.y == 0.0 {
                    // Whole pixels keep it sharp.
                    let (dx, dy) = (r.left.round() - r.left, r.top.round() - r.top);
                    r = D2D_RECT_F {
                        left: r.left + dx,
                        top: r.top + dy,
                        right: (r.right + dx).round(),
                        bottom: (r.bottom + dy).round(),
                    };
                }
                self.canvas.image(&b, r, p.a)
            }
            None => self.canvas.round(r, size * 0.24 * s, self.ink(0.10 * p.a), None),
        }
    }

    pub(super) fn glyph_tile(&self, p: Pen, g: char, x: f32, y: f32, size: f32) {
        let r = self.at(p, [x, y, size, size]);
        self.canvas.round(r, size * 0.26 * self.place.scale, self.ink(0.10 * p.a), None);
        self.canvas.text(&g.to_string(), &self.canvas.glyph, r, self.ink(0.9 * p.a));
    }

    /// How far a pinned app has come in while the menu opens.
    pub(super) fn arrival(&self, p: Pen, n: usize) -> Pen {
        let wait = (n / COLS) as f32 * 0.014 + (n % COLS) as f32 * 0.005;
        let t = ease((self.age - wait) / (OPENING - 0.055));
        Pen { y: p.y + (1.0 - t) * 22.0, a: p.a * t, ..p }
    }

    pub(super) fn draw_page(&self, page: Page, p: Pen, scroll: f32) {
        let (c, v) = (&self.canvas, view(page, self.h));
        let b = body(page, &self.shape);
        if page != Page::Home {
            self.brush(p.a).card(
                self.at(p, [ds::EDGE, BODY_Y, W - 2.0 * ds::EDGE, self.h - FOOT_H - BODY_Y]),
                0.0,
                false,
            );
        }
        if page == Page::All {
            self.circle(p, Spot::Back, [ds::EDGE + 10.0, BODY_Y + 10.0, 28.0, 28.0], '\u{E72B}');
            c.text("All apps", &c.head, self.at(p, [ds::EDGE + 50.0, BODY_Y, 200.0, LINE_H]), self.ink(p.a));
            let count = self.shape.groups.len();
            let top = b.titles.iter().rposition(|t| t.1 <= scroll + 8.0).unwrap_or(0);
            for (n, (l, _)) in self.shape.groups.iter().enumerate() {
                let on = n == top || (page == self.page && self.cur == Some(Spot::Letter(n)));
                c.text(
                    &l.to_string(),
                    &c.small,
                    self.at(p, strip(n, count, self.h)),
                    self.ink(if on { 1.0 } else { ds::FAINT } * p.a),
                );
            }
        }
        c.clip(self.at(Pen { x: 0.0, y: 0.0, a: 1.0 }, v));
        let q = Pen { y: p.y + v[1] - scroll, ..p };
        let seen = |y: f32, h: f32| y + h > scroll - 24.0 && y < scroll + v[3];
        for (n, (y, h)) in b.cards.iter().enumerate() {
            // The last one reaches down to the cards at the bottom.
            let h = if n + 1 == b.cards.len() { h.max(v[3] - y) } else { *h };
            self.brush(p.a).card(self.at(q, [ds::EDGE, *y, W - 2.0 * ds::EDGE, h]), 0.0, false);
        }
        if page == self.page {
            self.draw_glow(p.a);
        }
        for (t, y) in b.titles.iter().filter(|t| seen(t.1, HEAD_H)) {
            c.text(
                t,
                &c.head,
                self.at(
                    q,
                    [
                        PAD + 8.0,
                        if page == Page::Home { *y + 2.0 } else { *y },
                        300.0,
                        if page == Page::Home { HEAD_H - 2.0 } else { 28.0 },
                    ],
                ),
                self.ink(if page == Page::Home { 1.0 } else { ds::QUIET } * p.a),
            );
        }
        if page == Page::Home && self.shape.pins == 0 {
            let t = if self.loaded { "Right-click an app to pin it here" } else { "Getting your apps…" };
            c.text(t, &self.tile_text, self.at(q, [PAD, HEAD_H, W - 2.0 * PAD, CELL.1]), self.ink(0.5 * p.a));
        }
        for (s, b) in b.spots.iter().filter(|z| seen(z.1[1], z.1[3])) {
            self.draw_spot(page, *s, *b, q);
        }
        c.unclip();
        // A hint of more below or above.
        let most = (b.height - v[3]).max(0.0);
        if most > 1.0 {
            let tall = (v[3] * v[3] / b.height).max(28.0);
            let x = if page == Page::All { W - 7.0 } else { W - 9.0 };
            c.round(
                self.at(Pen { y: 0.0, ..p }, [x, v[1] + (v[3] - tall) * (scroll / most).clamp(0.0, 1.0), 3.0, tall]),
                1.5 * self.place.scale,
                self.ink(0.22 * p.a),
                None,
            );
        }
    }

    /// The highlight that follows the pointer: above the cards, below what lies in them.
    /// Cards and round buttons of their own light up by themselves.
    pub(super) fn draw_glow(&self, a: f32) {
        let own = matches!(
            self.cur,
            Some(Spot::Input | Spot::Clear | Spot::Back | Spot::AllApps | Spot::User | Spot::Power | Spot::Off(_))
        );
        if self.glow.1 > 0.0 && self.glow_page == self.page && !own {
            let deeper = if self.pressed.is_some() && self.pressed == self.cur { 1.7 } else { 1.0 };
            let r = self.at(Pen { x: 0.0, y: 0.0, a: 1.0 }, self.glow.0);
            self.brush(self.glow.1 * a).mark(r, ds::INNER_R, deeper, self.keyed && self.page != Page::Search);
        }
    }

    pub(super) fn draw_spot(&self, page: Page, s: Spot, b: Box4, p: Pen) {
        let c = &self.canvas;
        let [x, y, w, h] = b;
        match s {
            Spot::AllApps => {
                let hot = if self.cur == Some(s) { self.glow.1 } else { 0.0 };
                self.brush(p.a).pill(self.at(p, b), "", false, hot, self.keyed && self.cur == Some(s), None);
                c.text("All apps", &c.small, self.at(p, [x + 6.0, y, w - 26.0, h]), self.ink(0.95 * p.a));
                c.text("\u{E76C}", &c.mark, self.at(p, [x + w - 25.0, y, 18.0, h]), self.ink(ds::QUIET * p.a));
            }
            Spot::Pin(n) => {
                let Some(a) = self.app_at(s) else { return };
                let p = if page == Page::Home { self.arrival(p, n) } else { p };
                self.icon(p, a, x + (w - TILE) / 2.0, y + 11.0, TILE);
                c.text(&a.name, &self.tile_text, self.at(p, [x + 4.0, y + 62.0, w - 8.0, 22.0]), self.ink(0.92 * p.a));
            }
            Spot::Recent(_) => {
                let Some(a) = self.app_at(s) else { return };
                let now = catalog::now();
                let new = catalog::is_new(a, now);
                let p = self.arrival(p, COLS * 3);
                self.icon(p, a, x + 9.0, y + 9.0, 32.0);
                c.text(&a.name, &c.row, self.at(p, [x + 51.0, y + 6.0, w - 58.0, 20.0]), self.ink(0.95 * p.a));
                let (t, col) = if new {
                    ("New".to_string(), self.brush(p.a).fade(self.place.look.live_text()))
                } else {
                    (catalog::ago(a.last, now), self.ink(ds::QUIET * p.a))
                };
                c.text(&t, &c.caption, self.at(p, [x + 51.0, y + 26.0, w - 58.0, 17.0]), col);
            }
            Spot::App(_) => {
                let Some(a) = self.app_at(s) else { return };
                self.icon(p, a, x + 8.0, y + 7.0, 30.0);
                c.text(&a.name, &c.row, self.at(p, [x + 47.0, y, w - 53.0, h]), self.ink(0.92 * p.a));
            }
            Spot::Hit(n) => {
                if n >= self.hits.len() {
                    return;
                }
                let (y, a) = self.rows.get(&self.hit_key(n)).copied().unwrap_or((y, 1.0));
                let p = Pen { a: p.a * a, ..p };
                let best = h == BEST_H;
                let size = if best { 44.0 } else { 28.0 };
                let (ix, iy) = (x + if best { 12.0 } else { 20.0 }, y + (h - size) / 2.0);
                let (name, kind) = match &self.hits[n] {
                    Hit::App(i) => {
                        self.icon(p, &self.apps[*i], ix, iy, size);
                        (self.apps[*i].name.clone(), "App")
                    }
                    Hit::Setting(i) => {
                        self.glyph_tile(p, '\u{E713}', ix, iy, size);
                        (search::SETTINGS[*i].0.to_string(), "Windows settings")
                    }
                    Hit::Windows => {
                        self.glyph_tile(p, '\u{E721}', ix, iy, size);
                        (format!("Search Windows for “{}”", self.edit.string()), "")
                    }
                };
                let tx = x + 70.0;
                if best {
                    c.text(&name, &self.input_text, self.at(p, [tx, y + 12.0, w - 130.0, 23.0]), self.ink(p.a));
                    c.text(kind, &c.caption, self.at(p, [tx, y + 35.0, w - 130.0, 17.0]), self.ink(ds::QUIET * p.a));
                } else {
                    c.text(&name, &c.row, self.at(p, [tx, y, w - 130.0, h]), self.ink(0.95 * p.a));
                }
                if self.cur == Some(s) {
                    c.text("Enter ↵", &c.small, self.at(p, [x + w - 66.0, y, 56.0, h]), self.ink(0.5 * p.a));
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_input(&self) {
        let (c, s) = (&self.canvas, self.place.scale);
        let p = Pen { x: 0.0, y: 0.0, a: 1.0 };
        let at_input = !self.keyed || matches!(self.cur, Some(Spot::Hit(_)));
        self.brush(1.0).card(
            self.at(p, SEARCH),
            if self.cur == Some(Spot::Input) { 0.6 * self.glow.1 } else { 0.0 },
            false,
        );
        let [x, y, w, h] = SEARCH;
        c.text("\u{E721}", &c.glyph, self.at(p, [x + 7.0, y, 36.0, h]), self.ink(ds::QUIET));
        let left = x + 46.0;
        let room = w - 46.0 - 48.0;
        c.clip(self.at(p, [left - 2.0, y, room + 4.0, h]));
        if self.edit.text.is_empty() {
            c.text("Search apps and settings", &self.input_text, self.at(p, [left, y, room, h]), self.ink(0.45));
        }
        // A bar at the end makes trailing spaces count.
        let width = |t: &[char]| {
            (c.text_width(&(t.iter().collect::<String>() + "|"), &self.input_text)
                - c.text_width("|", &self.input_text))
                / s
        };
        let caret = width(&self.edit.text[..self.edit.caret]);
        let shift = (caret - room).max(0.0);
        let all = self.edit.string();
        if self.edit.all {
            c.round(
                self.at(p, [left - 1.0, y + 12.0, width(&self.edit.text) + 2.0, h - 24.0]),
                3.0 * s,
                self.ink(0.26),
                None,
            );
        }
        c.text(&all, &self.input_text, self.at(p, [left - shift, y, 4000.0, h]), self.ink(1.0));
        if self.caret && at_input && !self.edit.all {
            c.round(self.at(p, [left + caret - shift, y + 14.0, 1.5, h - 28.0]), 0.0, self.ink(0.95), None);
        }
        c.unclip();
        if !all.is_empty() {
            self.circle(p, Spot::Clear, [x + w - 38.0, y + 10.0, 28.0, 28.0], '\0');
            c.text("\u{E711}", &c.mark, self.at(p, [x + w - 38.0, y + 10.0, 28.0, 28.0]), self.ink(0.9));
        }
    }

    pub(super) fn draw_foot(&self) {
        let (c, b) = (&self.canvas, self.brush(1.0));
        let p = Pen { x: 0.0, y: 0.0, a: 1.0 };
        let hot = |s: Spot| if self.cur == Some(s) { self.glow.1 } else { 0.0 };
        let ring = |s: Spot| self.keyed && self.cur == Some(s);
        let u = user_card(self.h);
        b.card(self.at(p, u), hot(Spot::User), ring(Spot::User));
        let face = self.at(p, [u[0] + 10.0, u[1] + 10.0, 28.0, 28.0]);
        c.round(face, 14.0 * b.s, b.ink(0.95), None);
        let first: String = self.user.chars().next().into_iter().flat_map(char::to_uppercase).collect();
        c.text(&first, &c.label, face, self.place.look.paper());
        c.text(&self.user, &c.head, self.at(p, [u[0] + 50.0, u[1], 300.0, u[3]]), b.ink(1.0));
        let k = power_card(self.h);
        b.card(self.at(p, k), if self.power { 1.0 } else { hot(Spot::Power) }, ring(Spot::Power));
        c.text("\u{E7E8}", &c.glyph, self.at(p, k), b.ink(0.95));
    }

    pub(super) fn draw_power(&self) {
        let (c, s, t) = (&self.canvas, self.place.scale, self.power_in);
        let p = Pen { x: 0.0, y: (1.0 - t) * 10.0, a: t };
        let b = power_box(self.h);
        let (l, brush) = (&self.place.look, self.brush(t));
        for n in 1..=4 {
            let g = n as f32 * 1.6;
            c.round(
                self.at(p, [b[0] - g, b[1] + 3.0 - g, b[2] + g * 2.0, b[3] + g * 2.0]),
                (ds::CARD_R + g) * s,
                (0.0, 0.0, 0.0, 0.04 * t),
                None,
            );
        }
        c.round(self.at(p, b), ds::CARD_R * s, (l.pop.0, l.pop.1, l.pop.2, t), Some(brush.fade(l.border)));
        for (n, (kind, name, glyph, confirm)) in POWER.iter().enumerate() {
            let r = [b[0] + ds::INSET, b[1] + ds::INSET + n as f32 * POWER_ROW, b[2] - 2.0 * ds::INSET, POWER_ROW];
            let armed = self.is_armed(*kind);
            let warn = brush.fade(ds::DANGER);
            if armed {
                c.round(self.at(p, r), ds::INNER_R * s, (warn.0, warn.1, warn.2, 0.16 * t), None);
            } else if self.cur == Some(Spot::Off(n)) {
                brush.mark(self.at(p, r), ds::INNER_R, 1.2, self.keyed);
            }
            let ink = if armed { warn } else { self.ink(0.93 * t) };
            c.text(&glyph.to_string(), &c.glyph, self.at(p, [r[0] + 4.0, r[1], 32.0, r[3]]), ink);
            c.text(if armed { confirm } else { name }, &c.row, self.at(p, [r[0] + 42.0, r[1], r[2] - 46.0, r[3]]), ink);
        }
    }

    /// The panel and its shadow never change, so they are drawn once.
    pub(super) fn draw_backdrop(&mut self) -> Result<()> {
        let l = self.place.look;
        if self.backdrop.is_some() && self.backdrop_for == l.panel {
            return Ok(());
        }
        let (s, p) = (self.place.scale, Pen { x: 0.0, y: 0.0, a: 1.0 });
        self.canvas.begin()?;
        let b = Brush { c: &self.canvas, s, look: &l, a: 1.0 };
        b.shadow(self.at(p, [0.0, 0.0, W, self.h]), ds::SHELL_R);
        b.shell(self.at(p, [0.0, 0.0, W, self.h]));
        self.canvas.end()?;
        let (w, h) = (self.canvas.w, self.canvas.h);
        let px = self.canvas.pixels().to_vec();
        (self.backdrop, self.backdrop_for) = (self.canvas.picture(&px, w, h), l.panel);
        Ok(())
    }

    pub(super) fn draw(&mut self) -> Result<()> {
        self.draw_backdrop()?;
        let (c, s) = (&self.canvas, self.place.scale);
        c.begin()?;
        let grown = 0.94 + 0.06 * ease(self.open);
        if grown < 1.0 {
            c.zoom(grown, c.w as f32 / 2.0, (self.h + EDGE) * s);
        }
        if let Some(b) = &self.backdrop {
            c.image(b, rect(0.0, 0.0, c.w as f32, c.h as f32), 1.0);
        }
        let t = ease(self.turned / TURN);
        // Going deeper moves left, coming back moves right; results rise.
        let side = if self.page == Page::All {
            1.0
        } else if self.from == Page::All {
            -1.0
        } else {
            0.0
        };
        if self.turned < TURN * 0.4 {
            let gone = 1.0 - self.turned / (TURN * 0.4);
            self.draw_page(self.from, Pen { x: -side * 40.0 * t, y: 0.0, a: gone * gone }, self.from_scroll);
        }
        self.draw_page(
            self.page,
            Pen { x: side * 40.0 * (1.0 - t), y: if side == 0.0 { 12.0 * (1.0 - t) } else { 0.0 }, a: t * t },
            self.scroll,
        );
        self.draw_input();
        self.draw_foot();
        if self.power_in > 0.0 {
            self.draw_power();
        }
        c.zoom(1.0, 0.0, 0.0);
        c.end()
    }
}
