//! Drawing the panel.

use super::*;

impl Panel {
    pub(super) fn at(&self, b: Box4) -> windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
        let s = self.place.scale;
        let (x, y) = self.shift.get();
        rect((b[0] + EDGE + x) * s, (b[1] + EDGE + y) * s, b[2] * s, b[3] * s)
    }

    pub(super) fn brush(&self) -> Brush<'_> {
        Brush { c: &self.canvas, s: self.place.scale, look: &self.place.look, a: self.fade.get() }
    }

    pub(super) fn ink(&self, a: f32) -> Rgba {
        self.brush().ink(a)
    }

    pub(super) fn faded(&self, c: Rgba) -> Rgba {
        self.brush().fade(c)
    }

    /// A spot in page dips, in canvas pixels.
    pub(super) fn spot(&self, x: f32, y: f32) -> (f32, f32) {
        let r = self.at([x, y, 0.0, 0.0]);
        (r.left, r.top)
    }

    /// How strongly a zone is highlighted, 0 to 1.
    pub(super) fn lit(&self, z: Zone) -> f32 {
        self.glow.iter().find(|g| g.0 == z).map_or(0.0, |g| g.1)
    }

    /// A round button in the middle of its box.
    pub(super) fn circle(&self, b: Box4, glyph: char, z: Zone) {
        let (x, y) = self.spot(b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
        let hot = if self.focus == Some(z) { 1.0 } else { self.lit(z) };
        self.brush().circle(x, y, b[2] / 2.0, glyph, 0.0, hot, 1.0);
    }

    /// `zones` are the round switch and the tile around it, or `None` if it cannot be used.
    pub(super) fn tile(&self, n: usize, glyph: char, name: &str, note: &str, zones: Option<(Zone, Zone)>) {
        let (c, t, b) = (&self.canvas, tile(n), self.brush());
        let dim = if zones.is_some() { 1.0 } else { 0.38 };
        let (inner, whole) = zones.map_or((0.0, 0.0), |z| (self.lit(z.0), self.lit(z.1)));
        b.card(self.at(t), whole, zones.is_some_and(|z| self.focus == Some(z.1)));
        let (x, y) = self.spot(t[0] + SWITCH.0, t[1] + SWITCH.1);
        if zones.is_some_and(|z| self.focus == Some(z.0)) {
            c.dot(x, y, (SWITCH.2 + 3.0) * b.s, b.ink(ds::RING));
        }
        b.circle(x, y, SWITCH.2, glyph, self.lamps[n], inner, dim);
        let text = |dy: f32| self.at([t[0] + TEXT, t[1] + dy, t[2] - TEXT - 20.0, 20.0]);
        c.text(name, &c.head, text(if note.is_empty() { 22.0 } else { 13.0 }), b.ink(dim));
        c.text(note, &c.caption, text(31.0), b.ink(ds::QUIET * dim));
        if zones.is_some() {
            // The arrow leans the way it leads.
            c.text(
                "\u{E76C}",
                &c.mark,
                self.at([t[0] + t[2] - 23.0 + 2.0 * whole, t[1], 18.0, t[3]]),
                b.ink(ds::FAINT + 0.5 * whole),
            );
        }
    }

    /// A level with its title above it and its value beside it, like the music card.
    pub(super) fn level(&self, y: f32, value: Option<u8>, faded: bool, waiting: bool, z: Zone) {
        let (c, b) = (&self.canvas, self.brush());
        let busy = if self.pressed == Some(z) || self.focus == Some(z) { 1.0 } else { self.lit(z) };
        let (x, mid) = self.spot(TRACK.0, y + BAR_Y);
        b.bar(x, mid, (TRACK.1 - TRACK.0) * b.s, value.map(|v| v as f32 / 100.0), busy, if faded { 0.45 } else { 1.0 });
        let text = value.map_or(if waiting { String::new() } else { "–".into() }, |v| v.to_string());
        c.text(
            &text,
            &c.number,
            self.at([TRACK.1 + 8.0, y, 44.0, ds::CARD_H]),
            b.ink(if value.is_some() && !faded { 1.0 } else { ds::FAINT }),
        );
    }

    pub(super) fn draw_main(&self) {
        let (c, s) = (&self.canvas, &self.state);
        // Which zones exist decides what is drawn as usable.
        let have = zones(Page::Main, s, &[], 0.0);
        let z = |z: Zone| have.iter().any(|(h, _)| *h == z).then_some(z);
        let radio = |n: usize, r: &Read<bool>, on: String| match r {
            Read::Got(on) if self.wanted[n].is_some() => if *on { "Turning on…" } else { "Turning off…" }.into(),
            Read::Waiting => String::new(),
            Read::Missing => "Unavailable".into(),
            Read::Got(false) => "Off".into(),
            Read::Got(true) => on,
        };
        let trying = |t: &Option<Attempt>, was: String| match t.as_ref().map(|t| &t.phase) {
            Some(Phase::Busy) => "Connecting…".into(),
            _ => was,
        };
        let reach = match s.reach {
            Reach::Portal => Some("Sign in to get online".to_string()),
            _ => s.network.clone(),
        };
        let wifi = trying(&s.wifi_try, radio(0, &s.wifi, reach.unwrap_or_else(|| "Not connected".into())));
        let live: Vec<&str> =
            s.devices.got().into_iter().flatten().filter(|d| d.connected).map(|d| d.name.as_str()).collect();
        let devices = match &live[..] {
            [] => "On".into(),
            [one] => one.to_string(),
            many => format!("{} devices", many.len()),
        };
        self.tile(0, '\u{E701}', "Wi-Fi", &wifi, z(Zone::Wifi).zip(z(Zone::WifiMore)));
        self.tile(
            1,
            '\u{E702}',
            "Bluetooth",
            &radio(1, &s.bluetooth, devices),
            z(Zone::Bluetooth).zip(z(Zone::BluetoothMore)),
        );

        let b = self.brush();
        let title = |y: f32, w: f32| self.at([TRACK.0, y + 9.0, w, 20.0]);
        let icon = |y: f32| self.spot(ds::EDGE + SWITCH.0, y + SWITCH.1);

        b.card(self.at(level(LIGHT_Y)), 0.0, false);
        let light = s.brightness.got().copied();
        let usable = |yes: bool| if yes { 1.0 } else { 0.38 };
        let (x, y) = icon(LIGHT_Y);
        b.circle(x, y, SWITCH.2, '\u{E706}', 0.0, 0.0, usable(light.is_some()));
        c.text("Brightness", &c.head, title(LIGHT_Y, 180.0), b.ink(usable(light.is_some())));
        self.level(LIGHT_Y, light, false, s.brightness == Read::Waiting, Zone::Brightness);

        b.card(self.at(level(SOUND_Y)), 0.0, false);
        let sound = s.volume.got().copied();
        let muted = sound.is_some_and(|v| v.1);
        let glyph = match sound {
            _ if muted => '\u{E74F}',
            Some((0, _)) => '\u{E992}',
            Some((1..=33, _)) => '\u{E993}',
            Some((34..=66, _)) => '\u{E994}',
            _ => '\u{E995}',
        };
        let (x, y) = icon(SOUND_Y);
        let on_mute = if self.focus == Some(Zone::Mute) { 1.0 } else { self.lit(Zone::Mute) };
        b.circle(x, y, SWITCH.2, glyph, 0.0, on_mute, usable(sound.is_some()));
        let name = match (&s.output, &s.volume) {
            (Some(n), _) => n.as_str(),
            (None, Read::Missing) => "No sound output",
            _ => "Sound",
        };
        let room = TRACK.1 - TRACK.0 - 16.0;
        let glow = if self.focus == Some(Zone::Output) { 1.0 } else { self.lit(Zone::Output) };
        c.text(name, &c.head, title(SOUND_Y, room), b.ink(1.0));
        let wide = (c.text_width(name, &c.head) / b.s).min(room);
        c.text(
            "\u{E76C}",
            &c.mark,
            self.at([TRACK.0 + wide + 1.0 + 2.0 * glow, SOUND_Y + 12.0, 16.0, 18.0]),
            b.ink(ds::FAINT + 0.5 * glow),
        );
        self.level(SOUND_Y, sound.map(|v| v.0), muted, s.volume == Read::Waiting, Zone::Volume);

        let [power, tray, gear] = foot();
        b.card(self.at(power), 0.0, false);
        if let Some((p, plugged)) = s.battery {
            let (x, y) = self.spot(power[0] + SWITCH.0, power[1] + LINE_H / 2.0);
            b.battery(x, y, 10.0, 3.0, p, plugged);
            c.text(&format!("{p}%"), &c.head, self.at([power[0] + TEXT, power[1], 44.0, LINE_H]), b.ink(1.0));
            c.text(
                if plugged { "Plugged in" } else { "On battery" },
                &c.caption,
                self.at([power[0] + TEXT + 40.0, power[1], 120.0, LINE_H]),
                b.ink(ds::QUIET),
            );
        } else {
            c.text("Plugged in", &c.head, self.at([power[0] + 20.0, power[1], 160.0, LINE_H]), b.ink(1.0));
        }
        for (at, glyph, zone) in [(tray, "\u{E70E}", Zone::Tray), (gear, "\u{E713}", Zone::Settings)] {
            b.card(self.at(at), self.lit(zone), self.focus == Some(zone));
            c.text(glyph, &c.glyph, self.at(at), b.ink(0.95));
        }
    }

    /// Warnings: amber, darker on a light panel.
    pub(super) fn amber(&self) -> Rgba {
        self.faded(self.place.look.amber())
    }

    pub(super) fn row_box(y: f32, open: f32) -> Box4 {
        [PAD, y + 1.0, W - 2.0 * PAD, ROW - 2.0 + open]
    }

    pub(super) fn draw_list(&self) {
        let (c, st, k) = (&self.canvas, &self.state, self.place.scale);
        let wifi = self.list == Page::Networks;
        let b = self.brush();
        b.card(self.at([ds::EDGE, ds::EDGE, W - 2.0 * ds::EDGE, LINE_H]), 0.0, false);
        b.card(self.at([ds::EDGE, LIST_CARD, W - 2.0 * ds::EDGE, H - ds::EDGE - LIST_CARD]), 0.0, false);
        self.circle([ds::EDGE + 8.0, ds::EDGE + 8.0, 28.0, 28.0], '\u{E72B}', Zone::Back);
        self.circle([W - ds::EDGE - 36.0, ds::EDGE + 8.0, 28.0, 28.0], '\u{E713}', Zone::Foot);
        let title = if self.list == Page::Tray {
            "Background apps"
        } else if !wifi {
            "Bluetooth"
        } else if st.saved_only {
            "Saved networks"
        } else {
            "Wi-Fi"
        };
        c.text(title, &c.head, self.at([ds::EDGE + 48.0, ds::EDGE, 200.0, LINE_H]), self.ink(1.0));
        let note = if wifi {
            match (&st.wifi, &st.networks) {
                (Read::Got(false), _) => "Wi-Fi is off",
                (_, Read::Waiting) => "Looking for networks…",
                (_, Read::Missing) => "Windows could not list networks",
                (_, Read::Got(l)) if l.is_empty() => "No networks found",
                _ => "",
            }
        } else if self.list == Page::Tray {
            match &st.tray {
                Read::Waiting => "Looking for apps…",
                Read::Missing => "Windows could not list them",
                Read::Got(l) if l.is_empty() => "No apps in the background",
                _ => "",
            }
        } else if st.bluetooth == Read::Got(false) {
            "Bluetooth is off"
        } else {
            ""
        };
        c.text(note, &c.small, self.at([PAD, LIST_Y, W - 2.0 * PAD, 80.0]), self.ink(0.6));
        c.clip(self.at([PAD, LIST_Y, W - 2.0 * PAD, LIST_H]));
        let list = self.placed(self.list);
        for (n, (r, y, open)) in list.iter().enumerate() {
            let y = LIST_Y + y - self.scroll;
            if y + ROW + open < LIST_Y || y > LIST_Y + LIST_H {
                continue;
            }
            let whole = Self::row_box(y, *open);
            let back = if *open > 0.0 { 0.7 } else { 0.0 } + 0.8 * self.lit(Zone::Row(n));
            b.mark(self.at(whole), ds::INNER_R, back, self.focus == Some(Zone::Row(n)));
            let line = |x: f32, dy: f32, w: f32| self.at([x, y + dy, w, 20.0]);
            // What is connected looks like a switch that is on.
            let (gx, gy) = self.spot(PAD + 22.0, y + ROW / 2.0);
            if r.live {
                b.circle(gx, gy, 14.0, r.glyph, 1.0, 0.0, 1.0);
            } else if let Some((_, art)) = self.art.iter().find(|a| a.0 == r.key) {
                c.image(
                    art,
                    self.at([PAD + 22.0 - TRAY_ICON / 2.0, y + (ROW - TRAY_ICON) / 2.0, TRAY_ICON, TRAY_ICON]),
                    self.fade.get(),
                );
            } else {
                c.text(&r.glyph.to_string(), &c.glyph, self.at([PAD + 5.0, y, 34.0, ROW]), self.ink(0.85));
            }
            let wide = W - 2.0 * PAD - 46.0 - 64.0;
            c.text(&r.name, &c.row, line(PAD + 46.0, if r.note.is_empty() { 11.0 } else { 3.0 }, wide), self.ink(1.0));
            // A problem may need the whole width to be read.
            c.text(
                &r.note,
                &c.caption,
                line(PAD + 46.0, 21.0, if r.warn { wide + 26.0 } else { wide }),
                if r.warn { self.amber() } else { self.ink(ds::QUIET) },
            );

            if r.busy {
                let t = self.clock.elapsed().as_secs_f32() * 5.0;
                for i in 0..3 {
                    let (x, dy) = self.spot(W - PAD - 30.0 + i as f32 * 7.0, y + ROW / 2.0);
                    let beat = 0.5 + 0.5 * (t - i as f32 * 0.9).sin();
                    c.dot(x, dy, (1.5 + 0.7 * beat) * k, self.ink(0.35 + 0.65 * beat));
                }
            } else {
                let more = r.has_more();
                if more {
                    let m = [W - PAD - 33.0, y + 7.0, 28.0, ROW - 14.0];
                    let hot = if self.focus == Some(Zone::More(n)) { 1.0 } else { self.lit(Zone::More(n)) };
                    let (mx, my) = self.spot(m[0] + 14.0, y + ROW / 2.0);
                    c.dot(mx, my, 14.0 * k, self.ink(ds::BUTTON * hot));
                    c.text("\u{E712}", &c.mark, self.at(m), self.ink(ds::QUIET + 0.35 * hot));
                }
                if r.live {
                    let (x, y) = self.spot(W - PAD - if more { 46.0 } else { 19.0 }, y + ROW / 2.0);
                    c.dot(x, y, 3.0 * k, self.faded(ds::LIVE));
                } else if let Some(m) = r.mark {
                    let x = W - PAD - if more { 60.0 } else { 33.0 };
                    c.text(&m.to_string(), &c.mark, self.at([x, y, 28.0, ROW]), self.ink(ds::FAINT));
                }
            }
            if *open > 0.0 && r.below() > 0.0 {
                self.draw_open(n, r, y, *open);
            }
        }
        c.unclip();
        let all = list_height(&list);
        if all > LIST_H + 0.5 {
            let len = LIST_H * LIST_H / all;
            let y = LIST_Y + 6.0 + (LIST_H - 12.0 - len) * (self.scroll / (all - LIST_H)).min(1.0);
            c.round(self.at([W - ds::EDGE - 5.5, y, 2.5, len]), 1.25 * k, self.ink(0.3), None);
        }
    }

    /// The part of a row that opens: what to type and what to do.
    pub(super) fn draw_open(&self, n: usize, r: &Row, y: f32, open: f32) {
        let (c, k) = (&self.canvas, self.place.scale);
        let was = self.fade.get();
        self.fade.set(was * (open / r.below()).powi(2));
        // While the space is still opening it uncovers its contents rather than squeezing them.
        c.clip(self.at(Self::row_box(y, open)));
        if let Some(hint) = r.field {
            let f = field_box(y);
            c.round(self.at(f), f[3] / 2.0 * k, self.ink(0.07), Some(self.ink(if r.busy { 0.12 } else { 0.38 })));
            let room = f[2] - 60.0;
            let mut shown: Vec<char> = if self.reveal || hint == "Code" {
                self.typed.chars().collect()
            } else {
                vec!['•'; self.typed.chars().count()]
            };
            let width = |t: &[char]| c.text_width(&t.iter().collect::<String>(), &c.row) / k;
            // Keep the end in view.
            while width(&shown) > room {
                shown.remove(0);
            }
            let (text, x) = (shown.iter().collect::<String>(), f[0] + 14.0);
            if shown.is_empty() {
                c.text(hint, &c.row, self.at([x + 2.0, f[1], room, f[3]]), self.ink(0.4));
            }
            c.text(&text, &c.row, self.at([x, f[1], room + 8.0, f[3]]), self.ink(if r.busy { 0.5 } else { 1.0 }));
            let blink = self.clock.elapsed().as_millis() % 1060 < 560;
            if blink && !r.busy && matches!(self.focus, None | Some(Zone::Field(_))) {
                // Spaces at the end have no width of their own when measured.
                let tail = shown.iter().rev().take_while(|c| **c == ' ').count() as f32 * 3.6;
                c.round(
                    self.at([x + width(&shown) + tail + 1.0, f[1] + 8.0, 1.2, f[3] - 16.0]),
                    0.0,
                    self.ink(0.95),
                    None,
                );
            }
            if hint != "Code" {
                let hot = if self.focus == Some(Zone::Eye(n)) { 1.0 } else { self.lit(Zone::Eye(n)) };
                let e = [f[0] + f[2] - 32.0, f[1], 28.0, f[3]];
                c.text(
                    if self.reveal { "\u{ED1A}" } else { "\u{E7B3}" },
                    &c.glyph,
                    self.at(e),
                    self.ink(ds::QUIET + 0.4 * hot),
                );
            }
        }
        for (i, (d, name)) in r.buttons.iter().enumerate() {
            let b = button_box(r, y, i);
            let z = Zone::Button(n, i);
            let glow = self.lit(z);
            let ready = match d {
                Do::Submit => {
                    !r.busy
                        && (self.list == Page::Devices && !self.typed.is_empty() || wifi::valid_password(&self.typed))
                }
                _ => true,
            };
            let sure = self.ui.confirm == Some(*d) && matches!(d, Do::Forget | Do::Remove);
            let ink = if sure {
                Some(self.amber())
            } else if ready {
                None
            } else {
                Some(self.ink(ds::FAINT))
            };
            let primary = matches!(d, Do::Submit | Do::Yes | Do::SignIn) && ready;
            self.brush().pill(self.at(b), name, primary, glow, self.focus == Some(z), ink);
        }
        c.unclip();
        self.fade.set(was);
    }

    /// Let what just connected rise out of a blur, as the dock does when it opens.
    pub(super) fn draw_spark(&mut self) {
        let Some(mut sp) = self.spark.take() else { return };
        let list = self.placed(self.page);
        let still = self.scroll == self.scroll_to
            && list.iter().all(|(r, _, open)| *open == self.wanted_height(r))
            && self.turn == (self.page != Page::Main) as u8 as f32;
        if sp.started.is_none() && !still {
            self.spark = Some(sp);
            return;
        }
        let t = sp.started.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        if t >= intro::LENGTH {
            return;
        }
        let k = self.place.scale;
        let place = if self.page == Page::Main {
            Some(tile(sp.tile))
        } else {
            list.iter().find(|p| p.0.key == sp.key).map(|(_, y, open)| Self::row_box(LIST_Y + y - self.scroll, *open))
        };
        if let Some(b) = place {
            self.shift.set((0.0, H - height(self.turn)));
            let r = self.at(b);
            let limit = self.at(if self.page == Page::Main { b } else { [PAD, LIST_Y, W - 2.0 * PAD, LIST_H] });
            let (w, h) = ((r.right - r.left).ceil() as usize, (r.bottom - r.top).ceil() as usize);
            let (cw, ch) = (self.canvas.w, self.canvas.h);
            let (x0, y0) = (r.left.floor() as i32, r.top.floor() as i32);
            let (l, k2) = (self.place.look.panel, self.place.look.card);
            let on = |p: f32, c: f32| p * l.3 * (1.0 - k2.3) + c * k2.3;
            let back = [on(l.2, k2.2), on(l.1, k2.1), on(l.0, k2.0), on(1.0, 1.0)].map(|v| (v * 255.0) as u32);
            let px = self.canvas.pixels();
            let spot = |x: usize, y: usize| {
                let (x, y) = (x0 + x as i32, y0 + y as i32);
                (x >= 0 && x < cw && y >= limit.top.max(0.0) as i32 && y < (limit.bottom as i32).min(ch))
                    .then(|| ((y * cw + x) * 4) as usize)
            };
            if sp.light.as_ref().is_none_or(|l| l.1 != w || l.2.len() != w * h * 4) {
                let mut picture = vec![0u8; w * h * 4];
                for y in 0..h {
                    for x in 0..w {
                        if let Some(p) = spot(x, y) {
                            picture[(y * w + x) * 4..][..4].copy_from_slice(&px[p..p + 4]);
                        }
                    }
                }
                let empty = vec![0u8; w * h * 4];
                let radius = if self.page == Page::Main { ds::CARD_R } else { ds::INNER_R };
                sp.light = Some((
                    intro::Layers::new(&empty, &picture, w, [0.0, 0.0, w as f32, h as f32], radius * k, k),
                    w,
                    empty,
                ));
            }
            let (layers, _, frame) = sp.light.as_mut().unwrap();
            layers.draw(t, frame, w);
            let radius = if self.page == Page::Main { ds::CARD_R } else { ds::INNER_R } * k;
            for y in 0..h {
                for x in 0..w {
                    // The corners outside its rounded shape stay as they are.
                    let (qx, qy) = (
                        (radius - x as f32 - 0.5).max(x as f32 + 0.5 - w as f32 + radius).max(0.0),
                        (radius - y as f32 - 0.5).max(y as f32 + 0.5 - h as f32 + radius).max(0.0),
                    );
                    if qx.hypot(qy) > radius {
                        continue;
                    }
                    if let Some(p) = spot(x, y) {
                        let f = &frame[(y * w + x) * 4..][..4];
                        for i in 0..4 {
                            px[p + i] = (f[i] as u32 + back[i] * (255 - f[3] as u32) / 255).min(255) as u8;
                        }
                    }
                }
            }
        }
        self.spark = Some(sp);
    }

    /// Draw everything, the light included.
    pub fn render(&mut self) -> Result<()> {
        self.draw()?;
        if self.shown >= 1.0 {
            self.draw_spark();
        }
        Ok(())
    }

    pub(super) fn draw(&self) -> Result<()> {
        let (c, l, s) = (&self.canvas, &self.place.look, self.place.scale);
        // Opens and closes about the middle of its bottom edge, where its button is.
        let open = 1.0 - (1.0 - self.shown).powi(3);
        let tall = height(self.turn);
        c.begin()?;
        c.zoom(0.90 + 0.10 * open, c.w as f32 / 2.0, c.h as f32 - EDGE * s);
        self.shift.set((0.0, H - tall));
        let b = Brush { c, s, look: l, a: 1.0 };
        b.shadow(self.at([0.0, 0.0, W, tall]), ds::SHELL_R);
        b.shell(self.at([0.0, 0.0, W, tall]));
        // One page fades out to its side before the other comes in from the opposite one.
        c.clip(self.at([0.0, 0.0, W, tall]));
        let (out, come) = ((1.0 - self.turn * 2.2).max(0.0), ((self.turn - 0.4) / 0.6).max(0.0));
        if out > 0.0 {
            self.shift.set((-26.0 * (1.0 - out), H - tall));
            self.fade.set(out);
            self.draw_main();
        }
        if come > 0.0 {
            self.shift.set((26.0 * (1.0 - smooth(come)), H - tall));
            self.fade.set(come);
            self.draw_list();
        }
        c.unclip();
        self.fade.set(1.0);
        c.zoom(1.0, 0.0, 0.0);
        c.end()
    }
}
