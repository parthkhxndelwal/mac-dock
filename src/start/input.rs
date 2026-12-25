//! What clicks and keys do.

use super::*;

impl Panel {
    pub(super) fn typed(&mut self) {
        (self.typed_at, self.power, self.armed) = (Instant::now(), false, None);
        if self.edit.text.is_empty() {
            return self.turn(Page::Home); // the old results stay for as long as they fade
        }
        self.look_up();
        self.turn(Page::Search);
        (self.cur, self.keyed, self.scroll_to) = (Some(Spot::Hit(0)), false, 0.0);
    }

    pub(super) fn focus(&mut self, s: Option<Spot>) {
        (self.cur, self.keyed) = (s, s.is_some());
        let Some(s) = s else { return };
        if let Some((_, b)) = self.body().spots.iter().find(|z| z.0 == s) {
            let tall = view(self.page, self.h)[3];
            // With its title, where it has one.
            let top = b[1] - HEAD_H;
            if top < self.scroll_to {
                self.scroll_to = top.max(0.0);
            } else if b[1] + b[3] + 6.0 > self.scroll_to + tall {
                self.scroll_to = (b[1] + b[3] + 6.0 - tall).min(self.max_scroll());
            }
        }
    }

    pub(super) fn arrow(&mut self, k: VIRTUAL_KEY) {
        if self.power {
            let n = match (self.cur, k) {
                (Some(Spot::Off(n)), VK_DOWN) => (n + 1) % POWER.len(),
                (Some(Spot::Off(n)), VK_UP) => (n + POWER.len() - 1) % POWER.len(),
                (Some(Spot::Off(n)), _) => n,
                (_, VK_UP) => POWER.len() - 1,
                _ => 0,
            };
            self.armed = None;
            return self.focus(Some(Spot::Off(n)));
        }
        let z = self.body().spots;
        let last = z.last().map(|z| z.0);
        let next = match self.cur {
            Some(s @ (Spot::User | Spot::Power)) => match k {
                VK_LEFT => Some(Spot::User),
                VK_RIGHT => Some(Spot::Power),
                VK_UP => last,
                _ => Some(s),
            },
            Some(Spot::Back) => {
                if k == VK_DOWN || k == VK_RIGHT {
                    z.first().map(|z| z.0)
                } else {
                    None
                }
            }
            Some(s) if z.iter().any(|z| z.0 == s) => match step(&z, s, k) {
                Some(t) => Some(t),
                None if k == VK_DOWN || k == VK_RIGHT => Some(Spot::User),
                None if self.page == Page::All => Some(Spot::Back),
                None => None,
            },
            // From the search box: down into the page, past the link above the pins.
            _ => match k {
                VK_UP | VK_LEFT => None,
                _ => z.iter().find(|z| z.0 != Spot::AllApps).or(z.first()).map(|z| z.0),
            },
        };
        // The best match is where search starts and ends.
        self.focus(next.or((self.page == Page::Search).then_some(Spot::Hit(0))));
    }

    pub(super) fn tab(&mut self, back: bool) {
        let mut stops = vec![None];
        match self.page {
            Page::Home => stops.extend(
                [
                    Some(Spot::AllApps),
                    Some(Spot::Pin(0)).filter(|_| self.shape.pins > 0),
                    Some(Spot::Recent(0)).filter(|_| self.shape.recent > 0),
                ]
                .into_iter()
                .filter(|s| s.is_some()),
            ),
            Page::All => stops.extend([Some(Spot::Back), Some(Spot::App(0))]),
            Page::Search => stops = vec![Some(Spot::Hit(0))],
        }
        stops.extend([Some(Spot::User), Some(Spot::Power)]);
        let same = |a: &Option<Spot>| match (a, self.cur) {
            (Some(Spot::Pin(_)), Some(Spot::Pin(_)))
            | (Some(Spot::Recent(_)), Some(Spot::Recent(_)))
            | (Some(Spot::App(_)), Some(Spot::App(_)))
            | (Some(Spot::Hit(_)), Some(Spot::Hit(_))) => true,
            (a, b) => *a == b,
        };
        let at = stops.iter().position(same).unwrap_or(0) as i32;
        let next = (at + if back { -1 } else { 1 }).rem_euclid(stops.len() as i32);
        self.power = false;
        self.focus(stops[next as usize]);
    }

    pub(super) fn act(&mut self, s: Spot) -> Out {
        if let Some(a) = self.app_at(s) {
            return Out::Run(Action::App(a.id.clone(), false));
        }
        if !matches!(s, Spot::Off(_) | Spot::Power) {
            (self.power, self.armed) = (false, None);
        }
        match s {
            Spot::Clear => {
                self.edit = Edit::default();
                self.typed();
            }
            Spot::AllApps => self.turn(Page::All),
            Spot::Back => self.turn(Page::Home),
            Spot::Letter(n) => {
                if let Some((_, y)) = self.body().titles.get(n) {
                    self.scroll_to = y.min(self.max_scroll());
                }
            }
            Spot::Hit(n) => match self.hits.get(n) {
                Some(Hit::Setting(n)) => return Out::Run(Action::Open(search::SETTINGS[*n].2.into())),
                Some(Hit::Windows) => return Out::Run(Action::Open(windows_search(&self.edit.string()))),
                _ => {}
            },
            Spot::User => return Out::Run(Action::Open("ms-settings:yourinfo".into())),
            Spot::Power => (self.power, self.armed) = (!self.power, None),
            Spot::Off(n) => {
                let (p, _, _, confirm) = POWER[n];
                if self.armed.is_some_and(|(a, t)| a == p && t.elapsed() < Duration::from_millis(400)) {
                    return Out::Stay; // a double click is not a second thought
                }
                if confirm.is_empty() || self.is_armed(p) {
                    self.armed = None;
                    return Out::Run(Action::Power(p));
                }
                self.armed = Some((p, Instant::now()));
            }
            _ => {}
        }
        Out::Stay
    }

    /// Asked once already, and not too long ago.
    pub(super) fn is_armed(&self, p: Power) -> bool {
        self.armed.is_some_and(|(a, t)| a == p && t.elapsed() < Duration::from_secs(4))
    }

    pub(super) fn key(&mut self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> Out {
        let typing = self.page == Page::Search && !self.power && matches!(self.cur, None | Some(Spot::Hit(_)));
        self.typed_at = Instant::now();
        match k {
            VK_ESCAPE if self.power => (self.power, self.armed) = (false, None),
            VK_ESCAPE if !self.edit.text.is_empty() => {
                self.edit = Edit::default();
                self.typed();
            }
            VK_ESCAPE if self.page == Page::All => self.turn(Page::Home),
            VK_ESCAPE => return Out::Close,
            VK_TAB => self.tab(shift),
            VK_RETURN => {
                let s = self
                    .cur
                    .filter(|_| self.keyed || self.page == Page::Search)
                    .or((self.page == Page::Search).then_some(Spot::Hit(0)));
                if let (Some(id), true) =
                    (s.and_then(|s| self.app_at(s)).filter(|a| a.file.is_some()).map(|a| a.id.clone()), ctrl && shift)
                {
                    return Out::Run(Action::App(id, true)); // as in Windows' Start
                }
                return s.map_or(Out::Stay, |s| self.act(s));
            }
            VK_APPS => {
                if let (Some(s), true) = (self.cur, self.keyed || self.page == Page::Search) {
                    if let (Some(id), Some(b)) = (self.app_at(s).map(|a| a.id.clone()), self.box_of(s)) {
                        return Out::Menu(id, middle(b));
                    }
                }
            }
            VK_LEFT if typing => {
                self.edit.go(if ctrl { self.edit.word_left() } else { self.edit.caret.saturating_sub(1) })
            }
            VK_RIGHT if typing => self.edit.go(self.edit.caret + 1),
            VK_HOME if typing => self.edit.go(0),
            VK_END if typing => self.edit.go(usize::MAX),
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => self.arrow(k),
            VK_HOME => self.scroll_to = 0.0,
            VK_END => self.scroll_to = self.max_scroll(),
            VK_PRIOR => self.scroll_by(-view(self.page, self.h)[3] * 0.85),
            VK_NEXT => self.scroll_by(view(self.page, self.h)[3] * 0.85),
            VK_BACK if self.edit.text.is_empty() && self.page == Page::All => self.turn(Page::Home),
            VK_BACK | VK_DELETE if !self.edit.text.is_empty() => {
                self.edit.delete(k == VK_BACK, ctrl);
                self.typed();
            }
            VK_A if ctrl => self.edit.all = !self.edit.text.is_empty(),
            VK_V if ctrl => {
                if let Some(t) = clipboard() {
                    self.edit.insert(t.trim());
                    self.typed();
                }
            }
            _ => {}
        }
        Out::Stay
    }

    pub(super) fn letter(&mut self, unit: u16) {
        // Rarer characters come in two halves.
        let units = match self.half.take() {
            Some(h) => vec![h, unit],
            None if (0xD800..0xDC00).contains(&unit) => return self.half = Some(unit),
            None => vec![unit],
        };
        let s = String::from_utf16_lossy(&units);
        if s.chars().any(|c| !c.is_control()) {
            self.edit.insert(&s);
            if !self.edit.text.is_empty() {
                self.typed();
            }
        }
    }

    pub(super) fn handle(&mut self, e: Ev) -> Out {
        let dips = |x: f32, y: f32| (x / self.place.scale - EDGE, y / self.place.scale - EDGE);
        match e {
            Ev::Move(x, y) => {
                let at = dips(x, y);
                // The first one only says where the pointer happened to be.
                let moved = self.mouse.is_some_and(|m| m != at);
                self.mouse = Some(at);
                if moved {
                    let now = self.hit(at.0, at.1);
                    if now != self.cur && !(now.is_none() && self.page == Page::Search) {
                        if matches!(self.cur, Some(Spot::Off(_))) {
                            self.armed = None;
                        }
                        (self.cur, self.keyed) = (now, false);
                    }
                }
            }
            Ev::Leave => {
                if !self.keyed && self.page != Page::Search {
                    self.cur = None;
                }
            }
            Ev::Down(x, y) => {
                let (x, y) = dips(x, y);
                self.pressed = self.hit(x, y);
                if self.power && !matches!(self.pressed, Some(Spot::Off(_) | Spot::Power)) {
                    // A click beside the power menu only closes it.
                    (self.power, self.armed, self.pressed) = (false, None, None);
                }
            }
            Ev::Up(x, y) => {
                let (x, y) = dips(x, y);
                if let Some(s) = self.pressed.take().filter(|p| self.hit(x, y) == Some(*p)) {
                    (self.cur, self.keyed) = (Some(s), false);
                    return self.act(s);
                }
            }
            Ev::Right(x, y) => {
                let (x, y) = dips(x, y);
                if let Some(a) = self.hit(x, y).and_then(|s| self.app_at(s)) {
                    return Out::Menu(a.id.clone(), (x, y));
                }
            }
            Ev::Wheel(d) => self.scroll_by(-d as f32 / 120.0 * 96.0),
            Ev::Key(k) => {
                let held = |v: VIRTUAL_KEY| unsafe { GetKeyState(v.0 as i32) } < 0;
                return self.key(k, held(VK_CONTROL), held(VK_SHIFT));
            }
            Ev::Char(c) => self.letter(c),
            Ev::Theme => self.place.look = theme::look_of(&theme::theme()),
            Ev::Close => return Out::Close,
        }
        Out::Stay
    }

    /// Rows for an app's menu, with what each leads to.
    pub(super) fn app_menu(&self, id: &str) -> (Vec<Row>, Vec<Choice>) {
        let (mut rows, mut acts) = (vec![], vec![]);
        let Some(a) = self.apps.iter().find(|a| a.id == id) else { return (rows, acts) };
        let mut add = |t: &str, g: char, c: Choice| {
            rows.push(Row::Item(t.into(), Icon::Glyph(g)));
            acts.push(c);
        };
        add("Open", '\u{E8E5}', Choice::Run(Action::App(id.into(), false)));
        if let Some(f) = &a.file {
            add("Run as administrator", '\u{E7EF}', Choice::Run(Action::App(id.into(), true)));
            add("Open file location", '\u{E838}', Choice::Run(Action::File(f.clone())));
        }
        match self.pins.iter().filter(|p| self.apps.iter().any(|a| a.id == **p)).position(|p| p == id) {
            Some(n) => {
                if n > 0 {
                    add("Move to front", '\u{E898}', Choice::First);
                }
                add("Unpin from Start", '\u{E77A}', Choice::Pin);
            }
            None => add("Pin to Start", '\u{E718}', Choice::Pin),
        }
        add("Pin to dock", '\u{E840}', Choice::Run(Action::Dock(a.dock_target())));
        add("Uninstall", '\u{E74D}', Choice::Run(Action::Open("ms-settings:appsfeatures".into())));
        (rows, acts)
    }

    pub(super) fn choose(&mut self, id: &str, c: Choice) -> Out {
        match c {
            Choice::Run(a) => return Out::Run(a),
            Choice::Pin if self.pins.iter().any(|p| p == id) => self.pins.retain(|p| p != id),
            Choice::Pin => self.pins.push(id.into()),
            Choice::First => {
                self.pins.retain(|p| p != id);
                self.pins.insert(0, id.into());
            }
        }
        if self.saves {
            catalog::save_pins(&self.pins);
        }
        self.sort_out();
        self.scroll_by(0.0);
        self.cur = None;
        Out::Stay
    }

    pub(super) fn menu_look(&self) -> menu::Look {
        let l = &self.place.look;
        let v = if l.ink.0 > 0.5 { 0.18 } else { 0.97 };
        menu::Look { panel: (v, v, v + 0.01, 1.0), border: l.border, ink: l.ink }
    }

    pub(super) fn show_menu(&mut self, id: &str, at: (f32, f32), seen: u32) -> Out {
        let (rows, mut acts) = self.app_menu(id);
        let Ok(m) = menu::Menu::new(&rows, self.menu_look(), self.place.scale) else { return Out::Stay };
        let mut r = RECT::default();
        if let Some(h) = self.hwnd {
            let _ = unsafe { GetWindowRect(h, &mut r) };
        }
        let s = self.place.scale;
        let (x, y) = (r.left + ((at.0 + EDGE) * s) as i32, r.top + ((at.1 + EDGE) * s) as i32);
        // To the right of the pointer and above it, but below where there is no room.
        let tall = (rows.len() as f32 * 32.0 + 12.0) * s;
        let bottom = if y as f32 - tall < self.place.monitor.top as f32 { y + tall as i32 } else { y };
        match m.run(x + (108.0 * s) as i32, bottom, &self.place.monitor, || ASKED.load(SeqCst) != seen) {
            Some(n) if n < acts.len() => self.choose(id, acts.swap_remove(n)),
            _ => Out::Stay,
        }
    }
}
