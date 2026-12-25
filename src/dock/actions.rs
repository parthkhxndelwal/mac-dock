//! What clicks do, and the right-click menus.

use super::*;

impl Dock {
    /// The music button under the pointer.
    pub(super) fn hot_button(&self) -> Option<usize> {
        let n = self.hit(self.mouse).filter(|n| self.items[*n].kind == Kind::Music)?;
        let cell = &self.plan.cells[n];
        layout::music_button((self.mouse.0 - cell.x) / self.scale, (self.mouse.1 - self.top() - cell.y) / self.scale)
    }

    pub(super) fn click_music(&mut self) {
        if let Some(b) = self.hot_button() {
            if let Some(p) = &self.player {
                let _ = p.send([Command::Previous, Command::Toggle, Command::Next][b]);
            }
            return;
        }
        // Anywhere else brings the player forward.
        let Some(t) = &self.track else { return };
        let owns = |id: &apps::Identity| media::matches(&t.app, &id.aumid, &id.exe);
        let found =
            self.items.iter().flat_map(|i| &i.windows).find(|h| self.windows.identity(**h).is_some_and(|id| owns(&id)));
        if let Some(h) = found {
            activate(*h);
        }
    }

    pub(super) fn launch(&mut self, n: usize) {
        if let Some(a) = &self.items[n].app {
            open(&a.target);
            self.items[n].bounce = Some(Instant::now());
        }
    }

    pub(super) fn click(&mut self, at: (f32, f32)) {
        if self.slide > 0.5 {
            return; // still sliding in: the click was not meant for an icon
        }
        self.mouse = at;
        let Some(n) = self.hit(at) else { return };
        // The dock takes no focus, so the panel would not notice a click here.
        if !matches!(self.items[n].kind, Kind::Status | Kind::Music) {
            quick::close();
        }
        if self.items[n].kind != Kind::Start {
            start::close();
        }
        match self.items[n].kind {
            Kind::Start => self.start_menu(),
            Kind::Bin => open(BIN),
            Kind::Status => self.quick_settings(),
            Kind::Clock => press(&[VK_LWIN, VK_N]),
            Kind::Weather => press(&[VK_LWIN, VK_W]), // Windows' widgets board
            Kind::Battery => open("ms-settings:powersleep"),
            Kind::Music => self.click_music(),
            Kind::Note => self.click_note(),
            Kind::App => {
                let fg = unsafe { GetForegroundWindow() }.0 as isize;
                let wins = &self.items[n].windows;
                match wins.len() {
                    0 => self.launch(n),
                    1 if wins[0] == fg => {
                        let _ = unsafe { ShowWindowAsync(hwnd(fg), SW_MINIMIZE) };
                    }
                    // `windows` is front to back: the last one is the longest unseen, so
                    // repeated clicks cycle through all of them.
                    _ if wins.contains(&fg) => activate(wins[wins.len() - 1]),
                    _ => activate(wins[0]),
                }
            }
        }
    }

    /// Middle of an item on screen when nothing is magnified.
    pub(super) fn resting_x(&self, kind: Kind) -> i32 {
        let cells = self.arrange(&Pointer::NONE).cells;
        let n = self.items.iter().position(|i| i.kind == kind).unwrap_or(0);
        self.left() + (cells[n].x + cells[n].w / 2.0) as i32
    }

    /// Where things that pop up from the dock should end.
    pub(super) fn popup_bottom(&self) -> i32 {
        self.monitor.bottom - self.px(MARGIN + PANEL_H + 8.0) as i32
    }

    /// Open Quick Settings, or close it: ours, or Windows' if ours is off or broken.
    pub(super) fn quick_settings(&self) {
        let place = quick::Place {
            x: self.resting_x(Kind::Status),
            bottom: self.popup_bottom(),
            monitor: self.monitor,
            scale: self.dpi * text_size(),
            look: look_of(&self.theme),
        };
        if !self.own_quick || !quick::toggle(place) {
            quick::windows_flyout();
            self.place_quick_settings();
        }
    }

    /// Open Start, or close it: ours, or Windows' if ours is off or broken.
    pub(super) fn start_menu(&self) {
        let place = start::Place {
            x: (self.monitor.left + self.monitor.right) / 2,
            bottom: self.popup_bottom(),
            monitor: self.monitor,
            scale: self.dpi * text_size(),
            look: look_of(&self.theme),
        };
        if !self.own_start || !start::toggle(place) {
            winkey::windows_start();
        }
    }

    /// Pin what the Start menu asked for.
    pub(super) fn pin_wanted(&mut self) {
        for t in std::mem::take(&mut *start::TO_PIN.lock().unwrap()) {
            if let Some(a) = apps::describe(&t).filter(|a| !self.pins.iter().any(|p| p.id.key() == a.id.key())) {
                self.pins.push(a);
            }
        }
        apps::save_pins(&self.pins);
        self.refresh();
    }

    pub(super) fn place_quick_settings(&self) {
        place_quick_settings(self.resting_x(Kind::Status), self.popup_bottom(), self.monitor, self.dpi);
    }

    /// The menu for an item, with what each row does.
    pub(super) fn menu_rows(&self, n: usize) -> (Vec<Row>, Vec<Do>) {
        let (mut rows, mut acts) = (vec![], vec![]);
        let i = &self.items[n];
        let mut add = |row: Row, act: Do| {
            rows.push(row);
            acts.push(act);
        };
        let glyph = |t: &str, g: char| Row::Item(t.into(), Icon::Glyph(g));
        let page = |p: &'static str| Do::Open(p.into());
        let size = (16.0 * self.dpi).round() as usize;
        match (i.kind, &i.app) {
            (Kind::App, Some(app)) => {
                let mut ids: Vec<apps::Identity> = i.windows.iter().filter_map(|h| self.windows.identity(*h)).collect();
                ids.push(app.id.clone());
                for g in jump::groups(&ids, size) {
                    add(Row::Title(g.title), Do::Nothing);
                    for e in g.entries {
                        match e {
                            Some(e) => {
                                add(Row::Item(e.name, e.icon.map_or(Icon::None, Icon::Image)), Do::Launch(e.launch))
                            }
                            None => add(Row::Line, Do::Nothing),
                        }
                    }
                }
                if i.windows.len() > 1 {
                    add(Row::Title("Open windows".into()), Do::Nothing);
                    for h in &i.windows {
                        add(glyph(&apps::title(hwnd(*h)), '\u{E737}'), Do::Activate(*h));
                    }
                }
                add(Row::Line, Do::Nothing);
                add(
                    Row::Item(i.name.clone(), icons::bare_tile(&app.target, size).map_or(Icon::None, Icon::Image)),
                    Do::New,
                );
                add(
                    if i.pinned { glyph("Unpin from dock", '\u{E77A}') } else { glyph("Pin to dock", '\u{E718}') },
                    Do::Pin,
                );
                if !i.windows.is_empty() {
                    let explorer = i
                        .windows
                        .iter()
                        .any(|h| self.windows.identity(*h).is_some_and(|d| d.exe.ends_with("\\explorer.exe")));
                    if end_task_enabled() && !explorer {
                        add(glyph("End task", '\u{E71A}'), Do::EndTask);
                    }
                    add(
                        glyph(if i.windows.len() > 1 { "Close all windows" } else { "Close window" }, '\u{E711}'),
                        Do::Close,
                    );
                }
            }
            (Kind::Bin, _) => {
                add(glyph("Open", '\u{E8E5}'), Do::Open(BIN.into()));
                add(glyph("Empty Recycle Bin", '\u{E74D}'), Do::EmptyBin);
            }
            (Kind::Status, _) => {
                add(glyph("Network and internet settings", '\u{E774}'), page("ms-settings:network-status"));
                add(glyph("Sound settings", '\u{E767}'), page("ms-settings:sound"));
                add(glyph("Volume mixer", '\u{E9E9}'), page("ms-settings:apps-volume"));
                add(glyph("Power and battery settings", '\u{E83F}'), page("ms-settings:powersleep"));
            }
            (Kind::Note, _) => {
                add(glyph("Notification settings", '\u{EA8F}'), page("ms-settings:notifications"));
            }
            (Kind::Clock, _) => {
                add(glyph("Adjust date and time", '\u{E787}'), page("ms-settings:dateandtime"));
                add(glyph("Notification settings", '\u{EA8F}'), page("ms-settings:notifications"));
            }
            (Kind::Weather, _) => {
                add(glyph("Weather data by Open-Meteo.com", '\u{E774}'), page("https://open-meteo.com/"));
            }
            (Kind::Battery, _) => {
                add(glyph("Power and battery settings", '\u{E83F}'), page("ms-settings:powersleep"));
            }
            (Kind::Music, _) => {
                add(glyph("Volume mixer", '\u{E9E9}'), page("ms-settings:apps-volume"));
                add(glyph("Sound settings", '\u{E767}'), page("ms-settings:sound"));
            }
            _ => {}
        }
        if !matches!(i.kind, Kind::Start | Kind::App | Kind::Bin) {
            add(Row::Line, Do::Nothing);
            add(glyph("Task Manager", '\u{E9D9}'), page("taskmgr.exe"));
            add(glyph("Taskbar settings", '\u{E713}'), page("ms-settings:taskbar"));
            add(glyph("Show Windows taskbar", '\u{E90E}'), Do::Taskbar);
            add(Row::Line, Do::Nothing);
            add(glyph("Dock settings", '\u{E70F}'), Do::Settings);
            add(glyph("Quit dock", '\u{E7E8}'), Do::Quit);
        }
        // An app with no lists starts with the divider: drop it.
        if matches!(rows.first(), Some(Row::Line)) {
            rows.remove(0);
            acts.remove(0);
        }
        (rows, acts)
    }

    pub(super) fn look(&self) -> menu::Look {
        menu::Look { panel: self.theme.label, border: self.theme.border, ink: self.theme.ink }
    }

    pub(super) fn menu(&mut self, at: (f32, f32)) {
        let Some(n) = self.hit(at).filter(|_| self.slide < 0.5) else { return };
        if self.items[n].kind == Kind::Start {
            return press(&[VK_LWIN, VK_X]); // Windows' own menu for the Start button
        }
        let (rows, mut acts) = self.menu_rows(n);
        let Ok(menu) = menu::Menu::new(&rows, self.look(), self.dpi * text_size()) else { return };
        let c = &self.plan.cells[n];
        let mid = self.left() + (c.x + c.w / 2.0) as i32;
        let bottom = self.popup_bottom() + c.y.min(0.0) as i32; // clear of a magnified icon
        let before = unsafe { GetForegroundWindow() };
        let picked = menu.run(mid, bottom, &self.monitor, || {
            EVENTS.with_borrow(|q| {
                q.iter().any(|e| {
                    matches!(e, Ev::Click(_) | Ev::Middle(_) | Ev::Right(_) | Ev::WinA | Ev::WinTap | Ev::Quit)
                })
            })
        });
        self.stay_until = Instant::now() + Duration::from_millis(400);
        // Hand the keyboard back, unless the user has already moved on to another window.
        let now = unsafe { GetForegroundWindow() };
        if now.is_invalid() || now == self.hwnd {
            let _ = unsafe { SetForegroundWindow(before) };
        }
        match picked.map_or(Do::Nothing, |p| acts.swap_remove(p)) {
            Do::Nothing => {}
            Do::Launch(l) => l.run(),
            Do::Open(t) => open(&t),
            Do::Activate(h) => activate(h),
            Do::New => self.launch(n),
            Do::Taskbar => self.set_peek(true),
            Do::Settings => {
                settings::ensure();
                open(&settings::file().to_string_lossy());
            }
            Do::Quit => push(Ev::Quit),
            Do::Close => {
                for h in &self.items[n].windows {
                    let _ = unsafe { PostMessageW(Some(hwnd(*h)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                }
            }
            Do::EndTask => {
                for h in &self.items[n].windows {
                    apps::end_task(hwnd(*h));
                }
            }
            Do::EmptyBin => {
                // Windows asks for confirmation itself.
                let _ = unsafe { SHEmptyRecycleBinW(None, None, 0) };
                self.bitmaps.remove("*bin");
                self.load_bitmaps();
            }
            Do::Pin => {
                let i = &self.items[n];
                if i.pinned {
                    self.pins.retain(|p| p.id.key() != i.key);
                } else if let Some(a) = &i.app {
                    let mut a = a.clone();
                    // Store apps live in versioned folders, so remember them by id instead.
                    if let Some(d) = Some(&a.id.aumid)
                        .filter(|m| m.contains('!'))
                        .and_then(|m| apps::describe(&format!("shell:AppsFolder\\{m}")))
                    {
                        a = d;
                    }
                    self.pins.push(a);
                }
                apps::save_pins(&self.pins);
                self.refresh();
            }
        }
    }

    pub(super) fn set_peek(&mut self, on: bool) {
        taskbar::peek(on);
        if on {
            // The taskbar is in auto-hide; focusing its tray icons slides it into view.
            std::thread::sleep(Duration::from_millis(60));
            press(&[VK_LWIN, VK_B]);
        }
        self.peek = on.then(Instant::now);
        self.update_visibility();
    }
}
