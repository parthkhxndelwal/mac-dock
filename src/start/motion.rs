//! Everything that moves.

use super::*;

impl Panel {
    /// Move everything along by `dt` seconds. True while something still moves.
    pub(super) fn advance(&mut self, dt: f32) -> bool {
        let mut busy = false;
        let goal = if self.closing { 0.0 } else { 1.0 };
        if self.open != goal {
            let by = dt / if self.closing { CLOSING } else { OPENING };
            self.open = if self.closing { (self.open - by).max(0.0) } else { (self.open + by).min(1.0) };
            busy = true;
        }
        busy |= self.age < OPENING || self.turned < TURN;
        self.age += dt;
        self.turned += dt;
        busy |= glide(&mut self.scroll, self.scroll_to, dt, 0.055, 0.3);
        busy |= glide(&mut self.power_in, self.power as u8 as f32, dt, 0.035, 0.01);

        // The highlight slides from one thing to the next.
        let lit = self.cur.filter(|s| !matches!(s, Spot::Input | Spot::Off(_))).and_then(|s| self.box_of(s));
        if let Some(b) = lit {
            let near = self.glow.1 > 0.02
                && self.glow_page == self.page
                && (b[0] - self.glow.0[0]).abs() + (b[1] - self.glow.0[1]).abs() < 260.0;
            if near && self.scroll == self.scroll_to {
                for (g, to) in self.glow.0.iter_mut().zip(b) {
                    busy |= glide(g, to, dt, 0.035, 0.2);
                }
            } else {
                self.glow.0 = b;
            }
            self.glow_page = self.page;
        }
        busy |= glide(&mut self.glow.1, lit.is_some() as u8 as f32, dt, 0.04, 0.01);

        // Results keep their row while the text changes, and move only if they have to.
        if self.page == Page::Search {
            let b = self.body();
            let old = std::mem::take(&mut self.rows);
            for (s, at) in &b.spots {
                let Spot::Hit(n) = *s else { continue };
                let key = self.hit_key(n);
                let (mut y, mut a) = old.get(&key).copied().unwrap_or((at[1] + 10.0, 0.0));
                busy |= glide(&mut y, at[1], dt, 0.04, 0.2) | glide(&mut a, 1.0, dt, 0.045, 0.01);
                self.rows.insert(key, (y, a));
            }
        }
        if self.armed.is_some_and(|(p, _)| !self.is_armed(p)) {
            self.armed = None;
            busy = true;
        }
        let caret = self.typed_at.elapsed().as_millis() % 1060 < 560;
        if caret != self.caret {
            self.caret = caret;
            busy = true;
        }
        busy
    }

    pub(super) fn hit_key(&self, n: usize) -> String {
        match &self.hits[n] {
            Hit::App(a) => self.apps[*a].id.clone(),
            Hit::Setting(s) => search::SETTINGS[*s].2.into(),
            Hit::Windows => "*windows".into(),
        }
    }
}
