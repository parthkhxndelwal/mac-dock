//! Drawing the dock and its widgets.

use super::*;

impl Dock {
    /// How far off the ground a launching icon is, 0..=1.
    pub(super) fn hop(start: Instant) -> f32 {
        let t = (start.elapsed().as_secs_f32() / BOUNCE).fract();
        4.0 * t * (1.0 - t)
    }

    pub(super) fn paint(&mut self) {
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.05);
        self.last_frame = Instant::now();
        let rest = self.away() as u8 as f32;
        if self.slide == 1.0 && rest == 0.0 {
            // Come to the front only when called for. Insisting on it all the time would put the
            // dock above things that belong on top, like the screenshot overlay.
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            };
        }
        self.slide += (rest - self.slide) * (1.0 - (-dt / 0.045).exp());
        if (rest - self.slide).abs() < 0.004 {
            self.slide = rest;
        }
        let goal = if self.hover && self.intro.is_none() { 1.0 } else { 0.0 };
        self.amount += (goal - self.amount) * (1.0 - (-dt / 0.055).exp());
        if (goal - self.amount).abs() < 0.004 {
            self.amount = goal;
        }
        if let Some(n) = &mut self.note {
            let goal = !n.leaving as u8 as f32;
            n.open += (goal - n.open) * (1.0 - (-dt / 0.07).exp());
            if (goal - n.open).abs() < 0.004 {
                n.open = goal;
            }
            n.full += (n.goal() - n.full) * (1.0 - (-dt / 0.07).exp());
            if (n.goal() - n.full).abs() < 0.5 {
                n.full = n.goal();
            }
        }
        for i in &mut self.items {
            // Give up on apps that never show a window (tray apps), but land first.
            if i.bounce.is_some_and(|b| b.elapsed().as_secs_f32() > BOUNCE * 8.0) {
                i.bounce = None;
            }
        }

        self.plan = self.arrange(&Pointer { x: self.mouse.0, amount: self.amount, magnify: self.magnify });
        // Small icons in the grid have no neighbours to push aside: they just swell in place.
        let hot = self.hit(self.mouse).filter(|_| goal > 0.0 && self.compact());
        self.zooming = false;
        for (n, i) in self.items.iter_mut().enumerate() {
            let goal = (hot == Some(n)) as u8 as f32;
            i.zoom += (goal - i.zoom) * (1.0 - (-dt / 0.045).exp());
            if (goal - i.zoom).abs() < 0.01 {
                i.zoom = goal;
            }
            self.zooming |= i.zoom != goal;
        }

        if self.intro.is_some() {
            if self.paint_intro() {
                return;
            }
            self.intro = None;
            self.stay_until = Instant::now() + Duration::from_millis(900);
        }
        if self.canvas.begin().is_err() {
            return;
        }
        self.draw(true, true);
        if self.canvas.end().is_ok() {
            self.present();
        }
    }

    pub(super) fn present(&self) {
        let c = &self.canvas;
        let _ = c.present(self.hwnd, self.left(), self.monitor.bottom - c.h);
    }

    /// The panel's x, y, width and height.
    pub(super) fn panel(&self) -> [f32; 4] {
        [self.plan.x, self.top(), self.plan.w, self.px(PANEL_H)]
    }

    /// Paint the next frame of the startup animation. False once it is over.
    pub(super) fn paint_intro(&mut self) -> bool {
        let Some(mut intro) = self.intro.take() else { return false };
        let t = intro.started.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        if t >= intro::LENGTH {
            return false;
        }
        if intro.layers.is_none() {
            let mut shot = |panel, icons| {
                self.canvas.begin().ok()?;
                self.draw(panel, icons);
                self.canvas.end().ok()?;
                Some(self.canvas.pixels().to_vec())
            };
            let (Some(panel), Some(icons)) = (shot(true, false), shot(false, true)) else { return false };
            intro.layers = Some(intro::Layers::new(
                &panel,
                &icons,
                self.canvas.w as usize,
                self.panel(),
                CORNER * self.scale,
                self.scale,
            ));
        }
        let stride = self.canvas.w as usize;
        if let Some(l) = &intro.layers {
            l.draw(t, self.canvas.pixels(), stride);
        }
        self.present();
        self.intro = Some(intro);
        true
    }

    /// Draw the dock as it is now, in two halves so the intro can treat them apart.
    pub(super) fn draw(&self, with_panel: bool, with_items: bool) {
        let (s, c, t) = (self.scale, &self.canvas, &self.theme);
        let look = look_of(t);
        let b = design::Brush { c, s, look: &look, a: 1.0 };
        let top = self.top();
        if with_panel {
            let [x, y, w, h] = self.panel();
            // Invisible strip along the screen edge: touching it calls the dock back, and it
            // bridges the gap under the panel so the pointer never falls off.
            let strip = if self.slide > 0.0 { 2.0 } else { MARGIN * s };
            c.round(rect(x, c.h as f32 - strip, w, strip), 0.0, (0.0, 0.0, 0.0, 0.005), None);
            b.shell(rect(x, y, w, h));
        }
        if !with_items {
            return;
        }

        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        for (x, w) in self.plan.cards.iter().filter(|c| c.1 > 1.0) {
            let r = rect(*x, top + EDGE * s, *w, CARD_H * s);
            // The notification is always the last card.
            let last = self.plan.cards.last().is_some_and(|c| c.0 == *x);
            b.card(r, 0.0, false);
            if let Some(n) = self.note.as_ref().filter(|n| last && !n.note.buttons.is_empty()) {
                let light = if notify::is_call(&n.note.buttons) { design::LIVE } else { t.ink };
                c.wave(
                    r,
                    design::CARD_R * s,
                    s,
                    (light.0, light.1, light.2, design::GLOW * n.open),
                    self.born.elapsed().as_secs_f32(),
                );
            }
        }
        let grow = self.magnify.min(1.25) - 1.0;
        for (i, cell) in self.items.iter().zip(&self.plan.cells) {
            let (x, y) = (cell.x, top + cell.y);
            match i.kind {
                Kind::Clock => {
                    c.text(&self.clock.0, &c.big, rect(x, y + 9.0 * s, cell.w, 28.0 * s), t.ink);
                    c.text(&self.clock.1, &c.small, rect(x, y + 37.0 * s, cell.w, 18.0 * s), self.faint(0.6));
                }
                Kind::Weather => self.draw_weather(x, y),
                Kind::Battery => self.draw_battery(x + cell.w / 2.0, y + cell.h / 2.0),
                Kind::Music => self.draw_music(x, y),
                Kind::Note => self.draw_note(x, y, cell.w),
                _ => {
                    let size = cell.size * (1.0 + i.zoom * grow);
                    let (mid, floor) = (x + cell.w / 2.0, top + cell.floor);
                    // Swell from the middle in the grid, stand on the floor in the row.
                    let sink = (size - cell.size) / 2.0;
                    let hop = i.bounce.map_or(0.0, |b| Self::hop(b) * cell.size * 0.45);
                    if self.amount > 0.0 {
                        // Invisible, but stops clicks and hover falling through around the icon.
                        c.round(rect(x, y, cell.w, cell.h), 0.0, (0.0, 0.0, 0.0, 0.005), None);
                    }
                    let r = rect(mid - size / 2.0, floor - size + sink - hop, size, size);
                    match self.bitmap(i) {
                        Some(b) => c.image(b, r, 1.0),
                        None => c.round(r, size * 0.25, (0.5, 0.5, 0.55, 1.0), None),
                    }
                    if !i.windows.is_empty() {
                        let active = i.windows.contains(&fg);
                        let small = cell.size < ICON * s * 0.9;
                        let (down, r) = if small { (2.6, 1.3) } else { (6.0, 2.0) };
                        c.dot(
                            mid,
                            floor + down * s,
                            if active { r * 1.2 } else { r } * s,
                            self.faint(if active { 1.0 } else { 0.6 }),
                        );
                    }
                }
            }
        }

        if self.hover && self.amount > 0.3 {
            if let Some(n) = self.hit(self.mouse) {
                let (i, cell) = (&self.items[n], &self.plan.cells[n]);
                let name = match (i.kind, self.battery, &self.track) {
                    (Kind::Battery, Some((pct, ac)), _) => {
                        format!("Battery {pct}%{}", if ac { ", plugged in" } else { "" })
                    }
                    (Kind::Note, ..) => self.note.as_ref().map_or(String::new(), |n| {
                        if let Some(k) = self.on_call_button() {
                            n.note.buttons[k].clone()
                        } else if n.note.app.is_empty() {
                            n.note.title.clone()
                        } else {
                            n.note.app.clone()
                        }
                    }),
                    (Kind::Music, _, Some(t)) if t.artist.is_empty() => t.title.clone(),
                    (Kind::Music, _, Some(t)) => format!("{} · {}", t.title, t.artist),
                    _ => i.name.clone(),
                };
                let hop = i.bounce.map_or(0.0, |b| Self::hop(b) * cell.size * 0.45);
                let above = if i.is_icon() { cell.y.min(cell.floor - cell.size) - hop } else { 0.0 }.min(0.0);
                let w = (c.text_width(&name, &c.label) + 20.0 * s).min(420.0 * s);
                let x = (cell.x + cell.w / 2.0 - w / 2.0).clamp(4.0, (c.w as f32 - w - 4.0).max(4.0));
                let r = rect(x, (top + above - 33.0 * s).max(1.0), w, 26.0 * s);
                c.round(r, 7.0 * s, t.label, Some(t.border));
                c.text(&name, &c.label, r, t.ink);
            }
        }
    }

    pub(super) fn faint(&self, a: f32) -> Rgba {
        (self.theme.ink.0, self.theme.ink.1, self.theme.ink.2, a)
    }

    pub(super) fn draw_weather(&self, x: f32, y: f32) {
        let (s, c) = (self.scale, &self.canvas);
        let Some(w) = &self.weather else { return };
        // The degree sign hangs to the right so the number itself looks centred.
        c.text(&format!("{}°", w.now), &c.big, rect(x + 10.0 * s, y + 9.0 * s, 58.0 * s, 28.0 * s), self.theme.ink);
        c.text("Today", &c.small, rect(x + 8.0 * s, y + 37.0 * s, 56.0 * s, 18.0 * s), self.faint(0.6));
        for (n, d) in w.days.iter().enumerate() {
            let left = x + (72.0 + 36.0 * n as f32) * s;
            c.text(d.name, &c.small, rect(left, y + 4.0 * s, 36.0 * s, 17.0 * s), self.faint(0.55));
            self.draw_sky(d.sky, left + 18.0 * s, y + 31.0 * s);
            c.text(
                &format!("{}°", d.high),
                &c.small,
                rect(left + 1.0 * s, y + 42.0 * s, 36.0 * s, 18.0 * s),
                self.theme.ink,
            );
        }
    }

    /// A small grey weather sign centred on a point.
    pub(super) fn draw_sky(&self, sky: Sky, x: f32, y: f32) {
        let (s, c) = (self.scale, &self.canvas);
        // Opaque greys, so overlapping shapes do not show their seams.
        let light = self.theme.ink.0 < 0.5;
        let g = |v: f32| (v, v, v, 1.0);
        let (cloud, bright) = if light { (g(0.55), g(0.35)) } else { (g(0.60), g(0.82)) };
        let puff = |x: f32, y: f32| {
            c.dot(x - 3.6 * s, y + 0.8 * s, 3.4 * s, cloud);
            c.dot(x + 0.6 * s, y - 1.6 * s, 4.6 * s, cloud);
            c.dot(x + 4.6 * s, y + 1.0 * s, 3.2 * s, cloud);
            c.round(rect(x - 3.6 * s, y, 8.2 * s, 4.2 * s), 0.0, cloud, None);
        };
        let sun = |x: f32, y: f32, r: f32| {
            c.dot(x, y, r * s, bright);
            for k in 0..8 {
                let (b, a) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                c.line(
                    (x + a * (r + 2.0) * s, y + b * (r + 2.0) * s),
                    (x + a * (r + 3.4) * s, y + b * (r + 3.4) * s),
                    1.2 * s,
                    bright,
                );
            }
        };
        match sky {
            Sky::Clear => sun(x, y, 4.0),
            Sky::Partly => {
                sun(x + 3.2 * s, y - 3.0 * s, 2.9);
                puff(x - 1.4 * s, y + 2.0 * s);
            }
            Sky::Cloudy => puff(x - 0.5 * s, y),
            Sky::Fog => {
                puff(x - 0.5 * s, y - 2.6 * s);
                c.line((x - 6.0 * s, y + 4.4 * s), (x + 6.0 * s, y + 4.4 * s), 1.3 * s, bright);
                c.line((x - 4.0 * s, y + 7.2 * s), (x + 4.0 * s, y + 7.2 * s), 1.3 * s, bright);
            }
            Sky::Rain => {
                puff(x - 0.5 * s, y - 2.4 * s);
                for k in -1..=1 {
                    let x = x + k as f32 * 3.6 * s;
                    c.line((x + 0.7 * s, y + 4.4 * s), (x - 0.7 * s, y + 7.4 * s), 1.4 * s, bright);
                }
            }
            Sky::Snow => {
                puff(x - 0.5 * s, y - 2.4 * s);
                for (dx, dy) in [(-3.6, 4.8), (0.0, 7.0), (3.6, 4.8)] {
                    c.dot(x + dx * s, y + dy * s, 1.1 * s, bright);
                }
            }
            Sky::Storm => {
                puff(x - 0.5 * s, y - 2.4 * s);
                c.poly(
                    &[
                        (x + 1.2 * s, y + 2.0 * s),
                        (x - 1.8 * s, y + 5.4 * s),
                        (x + 0.2 * s, y + 5.4 * s),
                        (x - 0.8 * s, y + 8.4 * s),
                        (x + 2.6 * s, y + 4.6 * s),
                        (x + 0.6 * s, y + 4.6 * s),
                    ],
                    0.4 * s,
                    (0.98, 0.78, 0.30, 1.0),
                );
            }
        }
    }

    pub(super) fn draw_battery(&self, x: f32, y: f32) {
        let (s, c) = (self.scale, &self.canvas);
        let Some((pct, ac)) = self.battery else { return };
        let color = design::battery_color(pct, ac);
        design::Brush { c, s, look: &look_of(&self.theme), a: 1.0 }.battery(x, y, 24.0, 4.0, pct, ac);
        let up = if ac { 4.0 } else { 0.0 };
        c.text(
            &pct.to_string(),
            &c.number,
            rect(x - 20.0 * s, y - (10.0 + up) * s, 40.0 * s, 20.0 * s),
            self.theme.ink,
        );
        if ac {
            let y = y + 11.0 * s;
            c.poly(
                &[
                    (x + 1.2 * s, y - 4.6 * s),
                    (x - 2.8 * s, y + 0.6 * s),
                    (x - 0.2 * s, y + 0.6 * s),
                    (x - 1.2 * s, y + 4.6 * s),
                    (x + 2.8 * s, y - 0.6 * s),
                    (x + 0.2 * s, y - 0.6 * s),
                ],
                0.5 * s,
                color,
            );
        }
    }

    pub(super) fn draw_music(&self, x: f32, y: f32) {
        let (s, c) = (self.scale, &self.canvas);
        let Some(t) = &self.track else { return };
        let art = rect(x + 9.0 * s, y + 9.0 * s, 46.0 * s, 46.0 * s);
        match &self.art {
            Some(b) => c.image(b, art, 1.0),
            None => {
                c.round(art, 11.0 * s, self.faint(0.10), None);
                c.text("\u{EC4F}", &c.glyph, art, self.faint(0.7));
            }
        }
        let (tx, tw) = (x + 65.0 * s, 112.0 * s);
        let bar = t.time.progress(t.playing, media::now());
        // Without a length there is no bar: centre the two lines instead.
        let shift = if bar.is_some() { 0.0 } else { 6.0 * s };
        c.text(&t.title, &c.head, rect(tx, y + 7.0 * s + shift, tw, 20.0 * s), self.theme.ink);
        c.text(&t.artist, &c.caption, rect(tx, y + 26.0 * s + shift, tw, 18.0 * s), self.faint(design::QUIET));
        if let Some(p) = bar {
            let r = rect(tx, y + 48.0 * s, tw, 4.0 * s);
            c.round(r, 2.0 * s, self.faint(0.16), None);
            c.round(rect(tx, y + 48.0 * s, (tw * p).max(4.0 * s), 4.0 * s), 2.0 * s, self.faint(0.75), None);
        }
        let hot = self.hot_button().filter(|_| self.hover);
        for (n, (bx, r)) in layout::MUSIC_BUTTONS.iter().enumerate() {
            let (bx, by) = (x + bx * s, y + CARD_H / 2.0 * s);
            c.dot(bx, by, r * s, self.faint(if hot == Some(n) { 0.24 } else { 0.11 }));
            let ink = self.theme.ink;
            let wedge =
                |at: f32, w: f32, h: f32| c.poly(&[(at, by - h * s), (at + w * s, by), (at, by + h * s)], 1.0 * s, ink);
            match n {
                0 => {
                    wedge(bx - 0.4 * s, -5.0, 3.6);
                    wedge(bx + 5.0 * s, -5.0, 3.6);
                }
                2 => {
                    wedge(bx + 0.4 * s, 5.0, 3.6);
                    wedge(bx - 5.0 * s, 5.0, 3.6);
                }
                _ if t.playing => {
                    c.round(rect(bx - 5.0 * s, by - 6.0 * s, 3.6 * s, 12.0 * s), 1.2 * s, ink, None);
                    c.round(rect(bx + 1.4 * s, by - 6.0 * s, 3.6 * s, 12.0 * s), 1.2 * s, ink, None);
                }
                _ => wedge(bx - 3.6 * s, 9.0, 5.6),
            }
        }
    }
}
