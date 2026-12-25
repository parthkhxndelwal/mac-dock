//! What clicks and keys do.

use super::*;

impl Panel {
    pub(super) fn show_page(&mut self, page: Page) {
        self.close_row();
        (self.page, self.hot, self.focus) = (page, None, None);
        if page != Page::Main {
            (self.list, self.scroll, self.scroll_to) = (page, 0.0, 0.0);
        }
    }

    pub(super) fn set_slider(&mut self, z: Zone, to: u8, work: &Workers) {
        match z {
            Zone::Brightness if self.state.brightness.got().is_some_and(|v| *v != to) => {
                self.state.brightness = Read::Got(to);
                self.held[0] = Some(Instant::now());
                let _ = work.light.send(to);
            }
            Zone::Volume => {
                if let Read::Got((was, muted)) = self.state.volume {
                    if was != to {
                        self.state.volume = Read::Got((to, muted && to == 0));
                        self.held[1] = Some(Instant::now());
                        let _ = work.sound.send(Sound::Volume(to));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn nudge(&mut self, z: Zone, notches: i32, work: &Workers) {
        let (now, step) = match z {
            Zone::Brightness => (self.state.brightness.got().copied(), 5),
            _ => (self.state.volume.got().map(|v| v.0), 2),
        };
        if let Some(v) = now {
            self.set_slider(z, stepped(v, notches, step), work);
        }
    }

    /// Do what a zone is for. True if that ends the panel.
    pub(super) fn act(&mut self, z: Zone, work: &Workers) -> bool {
        let page = |p: &str| {
            crate::system::desktop::open(p);
            true
        };
        match z {
            Zone::Wifi => self.flip(0, work),
            Zone::Bluetooth => self.flip(1, work),
            Zone::WifiMore => {
                self.show_page(Page::Networks);
                let _ = work.net.send(Net::List);
            }
            Zone::BluetoothMore => self.show_page(Page::Devices),
            Zone::Tray => {
                self.show_page(Page::Tray);
                let _ = work.tray.send(Tray::List);
            }
            Zone::Back => self.show_page(Page::Main),
            Zone::Row(n) => {
                let Some(r) = self.rows().into_iter().nth(n) else { return false };
                return self.perform(r.tap, r.key, work);
            }
            Zone::More(n) => {
                let Some(r) = self.rows().into_iter().nth(n) else { return false };
                return self.perform(if r.menu { Do::Menu } else { Do::Expand }, r.key, work);
            }
            Zone::Button(n, b) => {
                let Some(r) = self.rows().into_iter().nth(n) else { return false };
                let Some((d, _)) = r.buttons.get(b) else { return false };
                return self.perform(*d, r.key, work);
            }
            Zone::Field(_) => self.keyboard(true),
            Zone::Eye(_) => self.reveal = !self.reveal,
            Zone::Foot => {
                return page(match self.page {
                    Page::Networks => "ms-settings:network-wifi",
                    Page::Tray => "ms-settings:taskbar",
                    _ => "ms-settings:bluetooth",
                })
            }
            Zone::Mute => {
                if let Read::Got((v, muted)) = self.state.volume {
                    self.state.volume = Read::Got((v, !muted));
                    self.held[1] = Some(Instant::now());
                    let _ = work.sound.send(Sound::Mute(!muted));
                }
            }
            Zone::Output => return page("ms-settings:sound"),
            Zone::Settings => return page("ms-settings:"),
            Zone::Brightness | Zone::Volume => {}
        }
        false
    }

    /// Do what a row or its button says. True if that ends the panel.
    pub(super) fn perform(&mut self, d: Do, key: String, work: &Workers) -> bool {
        let tell = |said| Some((key.clone(), said, Instant::now()));
        if !matches!(d, Do::Forget | Do::Remove) {
            self.ui.confirm = None;
        }
        self.ui.told = None;
        let network = || self.state.networks.got().and_then(|l| l.iter().find(|n| n.name == key)).cloned();
        match d {
            Do::Nothing => {}
            Do::Location | Do::WifiSettings | Do::SignIn => {
                crate::system::desktop::open(match d {
                    Do::Location => "ms-settings:privacy-location",
                    Do::WifiSettings => "ms-settings:network-wifi",
                    _ => "http://www.msftconnecttest.com/redirect",
                });
                return true;
            }
            Do::Expand => {
                if self.ui.open.as_ref() == Some(&key) {
                    self.close_row()
                } else {
                    self.open_row(&key, false)
                }
            }
            Do::Ask => self.open_row(&key, true),
            Do::Submit if self.page == Page::Devices => {
                let code = self.typed.trim().to_string();
                if !code.is_empty() {
                    let _ = work.bt.send(Bt::Answer(Some(code)));
                }
            }
            Do::Join | Do::Submit => {
                let Some(n) = network() else { return false };
                if self.is_busy() {
                    return false;
                }
                let password = (d == Do::Submit).then(|| Secret(self.typed.clone()));
                if password.as_ref().is_some_and(|p| !wifi::valid_password(&p.0)) {
                    self.ui.told = tell(Err("Passwords have 8 to 63 characters".into()));
                    return false;
                }
                if d == Do::Join {
                    self.close_row();
                }
                self.serial += 1;
                self.state.wifi_try = Some(Attempt { serial: self.serial, key, phase: Phase::Busy });
                let _ = work.net.send(Net::Join(self.serial, n, password));
            }
            Do::Cancel => {
                if self.state.wifi_try.as_ref().is_some_and(|t| t.phase == Phase::Busy) {
                    let _ = work.net.send(Net::GiveUp);
                }
                self.state.wifi_try = None;
                self.serial += 1; // whatever it still reports is no longer of interest
                self.close_row();
            }
            Do::Leave => {
                let _ = work.net.send(Net::Leave);
                self.close_row();
            }
            Do::Copy => {
                let Some(p) = network().and_then(|n| n.profile) else { return false };
                let done = wifi::saved_password(&p)
                    .and_then(|p| copy_secret(self.window, &p.0).map_err(|_| "The clipboard is in use, try again"));
                self.ui.told = tell(done.map(|_| Do::Copy).map_err(String::from));
            }
            Do::Forget | Do::Remove => {
                if self.ui.confirm.replace(d) != Some(d) {
                    return false;
                }
                if d == Do::Remove {
                    let _ = work.bt.send(Bt::Remove(key));
                } else if let Some(p) = network().and_then(|n| n.profile) {
                    let _ = work.net.send(Net::Forget(p));
                }
                self.close_row();
            }
            Do::Connect | Do::Disconnect | Do::Pair => {
                if self.is_busy() {
                    return false;
                }
                self.close_row();
                self.serial += 1;
                self.connecting = d != Do::Disconnect;
                self.state.bt_try = Some(Attempt { serial: self.serial, key: key.clone(), phase: Phase::Busy });
                let _ = work.bt.send(if d == Do::Pair {
                    Bt::Pair(self.serial, key)
                } else {
                    Bt::Connect(self.serial, key, self.connecting)
                });
            }
            Do::Search => {
                self.state.searching = true;
                let _ = work.bt.send(Bt::Search);
            }
            Do::Yes => _ = work.bt.send(Bt::Answer(Some(String::new()))),
            Do::No => _ = work.bt.send(Bt::Answer(None)),
            Do::Press => {
                let _ = work.tray.send(Tray::Press(key));
                return true;
            }
            // The panel stays until the menu takes over, as Windows' own does.
            Do::Menu => {
                let mut p = POINT::default();
                let _ = unsafe { GetCursorPos(&mut p) };
                let _ = work.tray.send(Tray::Menu(key, (p.x, p.y)));
            }
        }
        false
    }

    pub(super) fn typed(&mut self, c: char) {
        if !self.ui.asking
            || self.is_busy() && self.page == Page::Networks
            || !matches!(self.focus, None | Some(Zone::Field(_)))
        {
            return;
        }
        match c {
            '\u{8}' => _ = self.typed.pop(),
            '\u{7f}' => self.typed.clear(), // Ctrl+Backspace
            '\u{16}' => {
                if let Some(t) = pasted(self.window) {
                    self.typed.extend(t.trim_matches(['\r', '\n']).chars().filter(|c| !c.is_control()));
                }
            }
            c if !c.is_control() => self.typed.push(c),
            _ => return,
        }
        while self.typed.chars().count() > 64 {
            self.typed.pop();
        }
        self.ui.told = None;
    }

    pub(super) fn move_focus(&mut self, by: i32) {
        let z = self.zones();
        let at = self.focus.and_then(|f| z.iter().position(|(z, _)| *z == f));
        let n = z.len() as i32;
        let next = match at {
            Some(a) => (a as i32 + by).rem_euclid(n),
            None => {
                if by > 0 {
                    0
                } else {
                    n - 1
                }
            }
        };
        self.focus = Some(z[next as usize].0);
    }

    /// True closes the panel.
    pub(super) fn key(&mut self, k: VIRTUAL_KEY, work: &Workers) -> bool {
        let slider = self.focus.filter(|z| matches!(z, Zone::Brightness | Zone::Volume));
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        match k {
            VK_ESCAPE if self.ui.asking || self.ui.open.is_some() => {
                let key = self.ui.open.clone().unwrap_or_default();
                return self.perform(
                    if self.state.question.is_some() {
                        Do::No
                    } else if self.ui.asking {
                        Do::Cancel
                    } else {
                        Do::Expand
                    },
                    key,
                    work,
                );
            }
            VK_ESCAPE if self.page != Page::Main => return self.act(Zone::Back, work),
            VK_RETURN if self.ui.asking && matches!(self.focus, None | Some(Zone::Field(_))) => {
                let key = self.ui.open.clone().unwrap_or_default();
                return self.perform(Do::Submit, key, work);
            }
            VK_SPACE | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN
                if self.ui.asking && matches!(self.focus, None | Some(Zone::Field(_))) => {}
            VK_ESCAPE => return true,
            VK_TAB => self.move_focus(if shift { -1 } else { 1 }),
            VK_RIGHT | VK_UP if slider.is_some() => self.nudge(slider.unwrap(), 1, work),
            VK_LEFT | VK_DOWN if slider.is_some() => self.nudge(slider.unwrap(), -1, work),
            VK_RIGHT | VK_DOWN => self.move_focus(1),
            VK_LEFT | VK_UP => self.move_focus(-1),
            VK_RETURN | VK_SPACE => {
                if let Some(z) = self.focus {
                    return self.act(z, work);
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn handle(&mut self, e: Ev, work: &Workers) -> bool {
        match e {
            Ev::Move(x, y) => {
                let (x, y) = self.dips(x, y);
                if let Some(z @ (Zone::Brightness | Zone::Volume)) = self.pressed {
                    self.set_slider(z, percent_at(x), work);
                } else {
                    self.hot = hit(&self.zones(), x, y);
                }
            }
            Ev::Leave => self.hot = None,
            Ev::Down(x, y) => {
                let (x, y) = self.dips(x, y);
                self.focus = None;
                if self.ui.asking {
                    self.keyboard(true);
                }
                self.pressed = hit(&self.zones(), x, y);
                if let Some(z @ (Zone::Brightness | Zone::Volume)) = self.pressed {
                    self.focus = Some(z); // so the arrow keys carry on from here
                    self.set_slider(z, percent_at(x), work);
                }
            }
            Ev::Up(x, y) => {
                let (x, y) = self.dips(x, y);
                let was = self.pressed.take();
                let now = hit(&self.zones(), x, y);
                self.hot = now;
                if was.is_some() && was == now {
                    return self.act(now.unwrap(), work);
                }
            }
            Ev::Right(x, y) => {
                let (x, y) = self.dips(x, y);
                if let Some(Zone::Row(n) | Zone::More(n)) = hit(&self.zones(), x, y) {
                    if self.rows()[n].menu {
                        return self.act(Zone::More(n), work);
                    }
                }
            }
            Ev::Wheel(d) => {
                self.wheel += d;
                let notches = self.wheel / 120;
                self.wheel -= notches * 120;
                if notches != 0 {
                    match self.page {
                        Page::Networks | Page::Devices | Page::Tray => {
                            self.scroll_to =
                                (self.scroll_to - notches as f32 * ROW * 1.5).clamp(0.0, self.max_scroll());
                            self.hot = None;
                        }
                        Page::Main if self.hot == Some(Zone::Brightness) => self.nudge(Zone::Brightness, notches, work),
                        Page::Main => self.nudge(Zone::Volume, notches, work),
                    }
                }
            }
            Ev::Key(k) => return self.key(k, work),
            Ev::Char(c) => self.typed(c),
            Ev::Changed => {}
            Ev::Theme => {
                self.place.look = theme::look_of(&theme::theme());
                if let Some(sp) = &mut self.spark {
                    sp.light = None;
                }
            }
            Ev::Close => return true,
        }
        false
    }
}
