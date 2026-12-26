//! Notifications, calls and alarms at the dock's right end.

use super::*;

/// Which way the Answer button leans, -1 to 1: a short shake, then a rest.
pub(super) fn shake(seconds: f32) -> f32 {
    let t = seconds % 1.5;
    if t < SHAKES {
        (t / SHAKES * std::f32::consts::PI).sin() * (t * 6.5 * std::f32::consts::TAU).sin()
    } else {
        0.0
    }
}

/// Sides of the sender's photo and of the app's icon in its corner.
const PHOTO: f32 = 36.0;
const BADGE: f32 = 16.0;

/// The app that notifications under `name` come from, when Windows cannot open it by its id: such
/// an app has a shortcut of that name in the Start menu.
fn by_name(name: &str) -> Option<App> {
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return None;
    }
    ["APPDATA", "PROGRAMDATA"].iter().find_map(|root| {
        let f = std::path::PathBuf::from(std::env::var_os(root)?)
            .join("Microsoft\\Windows\\Start Menu\\Programs")
            .join(format!("{name}.lnk"));
        f.is_file().then(|| apps::describe(&f.to_string_lossy()))?
    })
}

impl Dock {
    /// Take in what the notification thread found.
    pub(super) fn sync_notes(&mut self) {
        for n in std::mem::take(&mut *notify::ARRIVED.lock().unwrap()) {
            if n.buttons.is_empty() {
                self.waiting.push_back(n);
            } else {
                self.call = Some(n);
            }
        }
        // After a burst only the latest matter; the rest are in the notification centre.
        while self.waiting.len() > 4 {
            self.waiting.pop_front();
        }
    }

    /// Bring in the next notification, or send off the one that has been up long enough.
    pub(super) fn step_notes(&mut self) -> bool {
        if self.intro.is_some() || self.still.is_some() || self.hidden {
            return false;
        }
        if let Some(c) = self.call.take().filter(|_| notify::ringing()) {
            match self.note.as_ref().map(|n| (n.open, n.full)) {
                Some((open, full)) => self.show_note(c, open, full),
                None => self.show_note(c, 0.0, layout::CALL_W),
            }
            self.refresh();
            return true;
        }
        let stay = if self.waiting.is_empty() { NOTE_STAYS } else { NOTE_HURRIES };
        match &mut self.note {
            Some(n) if n.leaving => {
                if n.open == 0.0 {
                    self.note = None;
                    self.stay_until = self.stay_until.max(Instant::now() + Duration::from_millis(250));
                    self.leave_at = Instant::now() + Duration::from_millis(700);
                    self.refresh();
                    return true;
                }
            }
            Some(n) if !n.note.buttons.is_empty() => {
                n.leaving = !notify::ringing();
                return n.leaving;
            }
            Some(n) if n.open == 1.0 && n.since.elapsed() > stay && !self.hover => {
                match self.waiting.pop_front() {
                    // The card stays open and only its contents change.
                    Some(next) => self.show_note(next, 1.0, layout::NOTE_W),
                    None => n.leaving = true,
                }
                return true;
            }
            Some(_) => {}
            None => {
                if let Some(next) = self.waiting.pop_front() {
                    self.show_note(next, 0.0, layout::NOTE_W);
                    self.refresh();
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn show_note(&mut self, note: notify::Note, open: f32, full: f32) {
        let photo = note.photo.as_ref().and_then(|p| {
            let t = icons::photo(&p.file, self.px(PHOTO).round() as usize)?;
            self.canvas.bitmap(&if p.round { icons::circle(t) } else { icons::rounded(t) })
        });
        let size = self.px(if photo.is_some() { BADGE } else { 30.0 }).round() as usize;
        let tile = (!note.aumid.is_empty())
            .then(|| {
                icons::app_tile(&format!("shell:AppsFolder\\{}", note.aumid), size)
                    .or_else(|| icons::photo(&toast::app_icon(&note.aumid)?, size).map(icons::rounded))
            })
            .flatten();
        self.note = Some(Shown {
            icon: tile.and_then(|t| self.canvas.bitmap(&t)),
            photo,
            note,
            since: Instant::now(),
            open,
            full,
            leaving: false,
        });
    }

    /// Is the light on a ringing card running? It is slow and soft, so it needs far fewer pictures
    /// than something that moves.
    pub(super) fn lit(&self) -> bool {
        !self.hidden && self.still.is_none() && self.note.as_ref().is_some_and(|n| !n.note.buttons.is_empty())
    }

    pub(super) fn light_every(&self) -> Duration {
        let call = self.note.as_ref().is_some_and(|n| notify::is_call(&n.note.buttons));
        if call && self.born.elapsed().as_secs_f32() % 1.5 < SHAKES {
            SHAKE_EVERY
        } else {
            LIGHT_EVERY
        }
    }

    pub(super) fn draw_note(&self, x: f32, y: f32, w: f32) {
        let (s, c) = (self.scale, &self.canvas);
        let Some(n) = &self.note else { return };
        // The contents only appear once the card has room for them.
        let a = ((n.open - 0.6) / 0.4).clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let ink = |k: f32| self.faint(k * a);
        let art = rect(x + 14.0 * s, y + 17.0 * s, 30.0 * s, 30.0 * s);
        match (&n.photo, &n.icon) {
            (Some(p), badge) => {
                let (px, py) = ((x + 12.0 * s).round(), (y + (CARD_H - PHOTO) / 2.0 * s).round());
                let side = (PHOTO * s).round();
                c.image(p, rect(px, py, side, side), a);
                if let Some(b) = badge {
                    let small = (BADGE * s).round();
                    let at = |v: f32| (v + side - small + 3.0 * s).round();
                    c.image(b, rect(at(px), at(py), small, small), a);
                }
            }
            (None, Some(b)) => c.image(b, art, a),
            (None, None) => {
                c.round(art, 9.0 * s, ink(0.10), None);
                c.text("\u{EA8F}", &c.glyph, art, ink(0.7));
            }
        }
        let tx = x + 54.0 * s;
        let count = n.note.buttons.len();
        let tw = if count == 0 {
            w - (layout::NOTE_W - 205.0) * s
        } else {
            layout::call_button_x(w / s, 0, count) * s - 64.0 * s
        }
        .max(0.0);
        let shift = if n.note.body.is_empty() { 10.0 * s } else { 0.0 };
        c.text(&n.note.title, &c.head, rect(tx, y + 12.0 * s + shift, tw, 20.0 * s), ink(1.0));
        c.text(&n.note.body, &c.caption, rect(tx, y + 33.0 * s, tw, 18.0 * s), ink(design::QUIET));
        for (k, name) in n.note.buttons.iter().enumerate() {
            let rad = layout::CALL_BUTTON / 2.0 * s;
            let (cx, cy) = (x + layout::call_button_x(w / s, k, count) * s + rad, y + CARD_H / 2.0 * s);
            let hot = self.hover && self.on_call_button() == Some(k);
            let act = notify::act(name);
            let look = look_of(&self.theme);
            // The one to answer with shakes, as a ringing phone does.
            let sway = if act == notify::Act::Answer { shake(self.born.elapsed().as_secs_f32()) } else { 0.0 };
            let state = |t: Rgba| {
                let k = if hot { 0.86 } else { 1.0 };
                let cx = cx + sway * 1.7 * s;
                c.dot(cx, cy, rad, (t.0 * k, t.1 * k, t.2 * k, a));
                // Hanging up is the same receiver, laid down.
                let turn = if act == notify::Act::Decline { 0.0 } else { -135.0 + 16.0 * sway };
                let down = if act == notify::Act::Decline { 0.6 * s } else { 0.0 };
                c.receiver(cx, cy + down, 9.5 * s, turn, (1.0, 1.0, 1.0, a));
            };
            let plain = |glyph: char, primary: bool| {
                design::Brush { c, s, look: &look, a }.circle(
                    cx,
                    cy,
                    layout::CALL_BUTTON / 2.0,
                    glyph,
                    primary as u8 as f32,
                    hot as u8 as f32,
                    1.0,
                );
            };
            match act {
                notify::Act::Answer => state(design::LIVE),
                notify::Act::Decline => state(design::DANGER),
                notify::Act::Dismiss => {
                    plain(' ', true);
                    let p = look.paper();
                    let tick = [(-5.6, 0.4), (-1.8, 4.2), (5.8, -4.0)].map(|(dx, dy)| (cx + dx * s, cy + dy * s));
                    c.line(tick[0], tick[1], 2.3 * s, (p.0, p.1, p.2, a));
                    c.line(tick[1], tick[2], 2.3 * s, (p.0, p.1, p.2, a));
                }
                notify::Act::Snooze => {
                    plain(' ', false);
                    c.moon(cx, cy, 7.0 * s, ink(1.0));
                }
                notify::Act::Again => plain('\u{E72C}', false),
                notify::Act::Other => plain('\u{E76C}', false),
            }
        }
        if count > 0 {
            return;
        }
        let (bx, by) = (x + w - (layout::NOTE_W - layout::NOTE_CLOSE.0) * s, y + CARD_H / 2.0 * s);
        c.dot(bx, by, layout::NOTE_CLOSE.1 * s, ink(if self.hover && self.on_close() { 0.24 } else { 0.11 }));
        let k = 3.6 * s;
        c.line((bx - k, by - k), (bx + k, by + k), 1.5 * s, ink(1.0));
        c.line((bx - k, by + k), (bx + k, by - k), 1.5 * s, ink(1.0));
    }

    /// The button of a call or an alarm under the pointer.
    pub(super) fn on_call_button(&self) -> Option<usize> {
        let n = self.hit(self.mouse).filter(|n| self.items[*n].kind == Kind::Note)?;
        let (cell, count) = (&self.plan.cells[n], self.note.as_ref()?.note.buttons.len());
        layout::call_button(
            (self.mouse.0 - cell.x) / self.scale,
            (self.mouse.1 - self.top() - cell.y) / self.scale,
            cell.w / self.scale,
            count,
        )
    }

    /// Is the pointer on the notification's close button?
    pub(super) fn on_close(&self) -> bool {
        self.hit(self.mouse).filter(|n| self.items[*n].kind == Kind::Note).is_some_and(|n| {
            let cell = &self.plan.cells[n];
            layout::note_close((self.mouse.0 - cell.x) / self.scale, (self.mouse.1 - self.top() - cell.y) / self.scale)
        })
    }

    /// Close it, or go to the app it came from.
    pub(super) fn click_note(&mut self) {
        if let Some(n) = self.note.as_ref().filter(|n| !n.note.buttons.is_empty()) {
            // It leaves by itself once Windows says it is over.
            if let Some(k) = self.on_call_button().filter(|_| !n.leaving && n.open > 0.9) {
                notify::press(k, &n.note.buttons[k]);
            }
            return;
        }
        let close = self.on_close();
        let Some(n) = self.note.as_mut().filter(|n| !n.leaving) else { return };
        n.leaving = true;
        let (id, name) = (n.note.aumid.clone(), n.note.app.clone());
        if close || id.is_empty() {
            return;
        }
        let window = |is: &dyn Fn(&apps::Identity) -> bool| {
            let all = self.items.iter().flat_map(|i| &i.windows);
            all.copied().find(|h| self.windows.identity(*h).is_some_and(|w| is(&w)))
        };
        if let Some(h) = window(&|w| w.aumid.eq_ignore_ascii_case(&id)) {
            return activate(h);
        }
        let target = format!("shell:AppsFolder\\{id}");
        if apps::describe(&target).is_some() {
            return open(&target);
        }
        let app = by_name(&name);
        let exe = format!("\\{}.exe", name.to_lowercase());
        let its = |w: &apps::Identity| app.as_ref().is_some_and(|a| a.id.owns(w)) || w.exe.ends_with(&exe);
        match (window(&its), &app) {
            (Some(h), _) => activate(h),
            (None, Some(a)) => open(&a.target),
            _ => {}
        }
    }
}
