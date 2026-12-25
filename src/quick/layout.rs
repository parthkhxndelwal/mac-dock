//! Where everything goes: pure geometry in dips, measured from the panel's corner.

use super::*;

pub(super) const W: f32 = 348.0;
pub(super) const TILE_W: f32 = (W - 2.0 * ds::EDGE - ds::GAP) / 2.0;
pub(super) const SWITCH: (f32, f32, f32) = (32.0, 32.0, 18.0); // the round button of a card: x, y, radius
pub(super) const TEXT: f32 = 60.0; // where a card's text begins
pub(super) const LIGHT_Y: f32 = ds::EDGE + ds::CARD_H + ds::GAP;
pub(super) const SOUND_Y: f32 = LIGHT_Y + ds::CARD_H + ds::GAP;
pub(super) const FOOT_Y: f32 = SOUND_Y + ds::CARD_H + ds::GAP;
/// A card with a single line, here and at the top of the lists.
pub(super) const LINE_H: f32 = 44.0;
pub(super) const MAIN_H: f32 = FOOT_Y + LINE_H + ds::EDGE;
/// The tallest page. The others stand on the same bottom edge.
pub(super) const H: f32 = 404.0;
pub(super) const TRACK: (f32, f32) = (ds::EDGE + TEXT, W - ds::EDGE - 58.0); // level ends
pub(super) const BAR_Y: f32 = 43.0;
// Lists: a card for the title and one for the rows.
pub(super) const PAD: f32 = ds::EDGE + ds::INSET;
pub(super) const ROW: f32 = 42.0;
pub(super) const LIST_CARD: f32 = ds::EDGE + LINE_H + ds::GAP;
pub(super) const LIST_Y: f32 = LIST_CARD + ds::INSET;
pub(super) const LIST_H: f32 = H - PAD - LIST_Y;

pub(super) type Box4 = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Main,
    Networks,
    Devices,
    Tray,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Wifi,
    WifiMore,
    Bluetooth,
    BluetoothMore,
    Brightness,
    Mute,
    Volume,
    Output,
    Tray,
    Settings,
    Back,
    Row(usize),
    /// The three dots at the end of a row.
    More(usize),
    Button(usize, usize),
    Field(usize),
    Eye(usize),
    Foot,
}

/// What a row or one of its buttons does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Do {
    #[default]
    Nothing,
    Expand,
    Location,
    WifiSettings,
    Join,
    Ask,
    Leave,
    Copy,
    Forget,
    SignIn,
    Connect,
    Disconnect,
    Pair,
    Remove,
    Search,
    Submit,
    Cancel,
    Yes,
    No,
    /// What a left and a right click on a tray icon do.
    Press,
    Menu,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    /// The network's name or the device's id: rows are followed by this, not by their place.
    pub(super) key: String,
    pub(super) glyph: char,
    pub(super) name: String,
    pub(super) note: String,
    pub(super) warn: bool,
    pub(super) live: bool,
    pub(super) busy: bool,
    pub(super) mark: Option<char>,
    pub(super) tap: Do,
    pub(super) buttons: Vec<(Do, String)>,
    /// The dots bring up the app's own menu.
    pub(super) menu: bool,
    /// Shows a text field with this written in it while empty.
    pub(super) field: Option<&'static str>,
}

/// What the user has open in a list.
#[derive(Clone, Debug, Default)]
pub struct Ui {
    pub(super) open: Option<String>,
    /// The open row wants something typed.
    pub(super) asking: bool,
    /// Forgetting and removing need a second click on the same button.
    pub(super) confirm: Option<Do>,
    /// Said on a row for a moment: what just worked, or why it did not.
    pub(super) told: Option<(String, std::result::Result<Do, String>, Instant)>,
}

pub(super) const FIELD_H: f32 = 82.0;
pub(super) const BUTTONS_H: f32 = 42.0;

impl Row {
    pub(super) fn has_more(&self) -> bool {
        (self.menu || !self.buttons.is_empty()) && self.field.is_none() && !self.busy
    }

    /// Height of what opens below the row.
    pub(super) fn below(&self) -> f32 {
        if self.field.is_some() {
            FIELD_H
        } else if self.buttons.is_empty() {
            0.0
        } else {
            BUTTONS_H
        }
    }
}

/// The list as it should be, from what is known and what the user has open.
pub fn rows(page: Page, s: &State, ui: &Ui) -> Vec<Row> {
    let mut out = match page {
        Page::Main => vec![],
        Page::Networks => network_rows(s, ui),
        Page::Devices => device_rows(s, ui),
        Page::Tray => tray_rows(s),
    };
    for r in &mut out {
        if let Some((_, said, _)) = ui.told.as_ref().filter(|t| t.0 == r.key) {
            match said {
                Ok(done) => r.buttons.iter_mut().filter(|b| b.0 == *done).for_each(|b| b.1 = "Copied".into()),
                Err(why) => (r.note, r.warn) = (why.clone(), true),
            }
        }
        for b in r.buttons.iter_mut().filter(|b| ui.open.as_ref() == Some(&r.key) && ui.confirm == Some(b.0)) {
            b.1 = "Sure?".into();
        }
    }
    out
}

pub(super) fn attempt<'a>(a: &'a Option<Attempt>, key: &str) -> Option<&'a Phase> {
    a.as_ref().filter(|a| a.key == key).map(|a| &a.phase)
}

pub(super) fn button(d: Do, name: &str) -> (Do, String) {
    (d, name.into())
}

pub(super) fn network_rows(s: &State, ui: &Ui) -> Vec<Row> {
    let mut out = vec![];
    if s.saved_only {
        out.push(Row {
            key: "\0location".into(),
            glyph: '\u{E707}',
            name: "Location is off in Windows".into(),
            note: "Turn it on to see networks nearby".into(),
            tap: Do::Location,
            ..Default::default()
        });
    }
    for n in s.networks.got().into_iter().flatten() {
        let phase = attempt(&s.wifi_try, &n.name);
        let busy = phase == Some(&Phase::Busy);
        let asking = ui.asking && ui.open.as_ref() == Some(&n.name);
        let mut r = Row {
            key: n.name.clone(),
            glyph: if s.saved_only { '\u{E701}' } else { signal_glyph(n) },
            name: n.name.clone(),
            live: n.joined,
            busy,
            mark: if n.joined {
                Some('\u{E73E}')
            } else if n.secure && n.profile.is_none() {
                Some('\u{E72E}')
            } else {
                None
            },
            ..Default::default()
        };
        (r.note, r.warn) = match phase {
            Some(Phase::Busy) => ("Connecting…".into(), false),
            Some(Phase::Failed(why) | Phase::Asks(why)) if !n.joined => (why.clone(), true),
            _ if n.joined => match s.reach {
                Reach::Internet => ("Connected".into(), false),
                Reach::Local => ("Connected, but no internet".into(), true),
                Reach::Portal => ("Sign in to get online".into(), true),
            },
            _ if n.profile.is_some() => (if s.saved_only { "" } else { "Saved" }.into(), false),
            _ if n.takes_password() => ("Needs a password".into(), false),
            _ if n.auth == Auth::Other => ("Needs an account, set up in Windows".into(), false),
            _ => ("Open".into(), false),
        };
        let copy = button(Do::Copy, "Copy password");
        (r.tap, r.buttons) = if n.joined {
            match s.reach {
                Reach::Portal => (
                    Do::SignIn,
                    vec![button(Do::SignIn, "Sign in"), button(Do::Leave, "Disconnect"), button(Do::Forget, "Forget")],
                ),
                _ => (Do::Expand, vec![button(Do::Leave, "Disconnect"), copy, button(Do::Forget, "Forget")]),
            }
        } else if n.profile.is_some() {
            (Do::Join, vec![button(Do::Join, "Connect"), copy, button(Do::Forget, "Forget")])
        } else if n.takes_password() {
            (Do::Ask, vec![])
        } else {
            (if n.auth == Auth::Other { Do::WifiSettings } else { Do::Join }, vec![])
        };
        if asking {
            r.field = Some("Password");
            r.tap = Do::Nothing;
        }
        if asking || busy {
            r.buttons = vec![button(Do::Cancel, "Cancel")];
        }
        if asking {
            r.buttons.push(button(Do::Submit, if busy { "Connecting…" } else { "Connect" }));
        }
        if busy {
            r.tap = Do::Nothing;
        }
        out.push(r);
    }
    out
}

pub(super) fn device_rows(s: &State, ui: &Ui) -> Vec<Row> {
    let mut out = vec![];
    if s.bluetooth != Read::Got(true) {
        return out;
    }
    let all = s.devices.got().map_or(&[][..], |d| d);
    let mut added = false;
    let add = Row {
        key: "\0add".into(),
        glyph: '\u{E710}',
        name: if s.searching { "Looking for devices…" } else { "Add a device" }.into(),
        note: if s.searching { "Put it in pairing mode" } else { "Find something new nearby" }.into(),
        busy: s.searching,
        tap: if s.searching { Do::Nothing } else { Do::Search },
        ..Default::default()
    };
    for d in all {
        if !d.paired && !std::mem::replace(&mut added, true) {
            out.push(add.clone());
        }
        let phase = attempt(&s.bt_try, &d.id);
        let busy = phase == Some(&Phase::Busy);
        let mut r = Row {
            key: d.id.clone(),
            glyph: match d.kind {
                Kind::Audio => '\u{E7F6}',
                Kind::Computer => '\u{E7F8}',
                Kind::Phone => '\u{E8EA}',
                Kind::Keyboard => '\u{E765}',
                Kind::Mouse => '\u{E962}',
                Kind::Gamepad => '\u{E7FC}',
                Kind::Other => '\u{E702}',
            },
            name: d.name.clone(),
            live: d.connected,
            busy,
            mark: d.connected.then_some('\u{E73E}'),
            ..Default::default()
        };
        (r.note, r.warn) = match phase {
            Some(Phase::Busy) if !d.paired => ("Pairing…".into(), false),
            Some(Phase::Busy) if d.connected => ("Disconnecting…".into(), false),
            Some(Phase::Busy) => ("Connecting…".into(), false),
            Some(Phase::Failed(why) | Phase::Asks(why)) => (why.clone(), true),
            _ if d.connected => ("Connected".into(), false),
            _ if !d.paired => ("Ready to pair".into(), false),
            _ if d.audio => ("Not connected".into(), false),
            _ => ("Connects when you use it".into(), false),
        };
        let remove = button(Do::Remove, "Remove");
        (r.tap, r.buttons) = match (d.paired, d.audio, d.connected) {
            (false, ..) => (Do::Pair, vec![]),
            (_, true, true) => (Do::Expand, vec![button(Do::Disconnect, "Disconnect"), remove]),
            (_, true, false) => (Do::Connect, vec![button(Do::Connect, "Connect"), remove]),
            _ => (Do::Expand, vec![remove]),
        };
        if busy {
            (r.tap, r.buttons) = (Do::Nothing, vec![]);
            match &s.question {
                Some(Question::Same(pin)) => {
                    (r.note, r.buttons) =
                        (format!("Does it show {pin}?"), vec![button(Do::No, "No"), button(Do::Yes, "Yes")])
                }
                Some(Question::Show(pin)) => r.note = format!("Type {pin} on the device"),
                Some(Question::Code) => {
                    r.note = "Enter its code, often 0000 or 1234".into();
                    if ui.asking {
                        r.field = Some("Code");
                    }
                    r.buttons = vec![button(Do::No, "Cancel"), button(Do::Submit, "Pair")];
                }
                None => {}
            }
        }
        out.push(r);
    }
    if !added {
        out.push(add);
    }
    out
}

pub(super) fn tray_rows(s: &State) -> Vec<Row> {
    let row = |t: &TrayIcon| Row {
        key: t.id.clone(),
        glyph: '\u{E71D}',
        name: t.name.clone(),
        tap: Do::Press,
        menu: true,
        ..Default::default()
    };
    s.tray.got().into_iter().flat_map(|l| l.iter()).map(row).collect()
}

pub(super) fn tile(n: usize) -> Box4 {
    [ds::EDGE + n as f32 * (TILE_W + ds::GAP), ds::EDGE, TILE_W, ds::CARD_H]
}

/// The cards with a level in them.
pub(super) fn level(y: f32) -> Box4 {
    [ds::EDGE, y, W - 2.0 * ds::EDGE, ds::CARD_H]
}

/// The cards at the bottom: battery, tray icons and settings.
pub(super) fn foot() -> [Box4; 3] {
    let end = |n: f32| [W - ds::EDGE - n * LINE_H - (n - 1.0) * ds::GAP, FOOT_Y, LINE_H, LINE_H];
    [[ds::EDGE, FOOT_Y, end(2.0)[0] - ds::GAP - ds::EDGE, LINE_H], end(2.0), end(1.0)]
}

/// The round switch in a tile. Only the circle itself switches; the rest of the tile leads to more.
pub(super) fn switch(t: Box4) -> Box4 {
    [t[0] + SWITCH.0 - SWITCH.2, t[1] + SWITCH.1 - SWITCH.2, SWITCH.2 * 2.0, SWITCH.2 * 2.0]
}

pub(super) fn inside(b: Box4, x: f32, y: f32) -> bool {
    x >= b[0] && x < b[0] + b[2] && y >= b[1] && y < b[1] + b[3]
}

/// A row where it stands in the list, and how far it is open below.
pub(super) type Placed = (Row, f32, f32);

pub(super) fn list_height(l: &[Placed]) -> f32 {
    l.last().map_or(0.0, |(_, y, open)| y + ROW + open)
}

/// The visible part of something in the list, or `None` when it is scrolled out.
pub(super) fn visible(b: Box4) -> Option<Box4> {
    let (top, end) = (b[1].max(LIST_Y), (b[1] + b[3]).min(LIST_Y + LIST_H));
    (end > top + 1.0).then_some([b[0], top, b[2], end - top])
}

pub(super) fn field_box(y: f32) -> Box4 {
    [PAD + 8.0, y + ROW + 1.0, W - 2.0 * PAD - 16.0, 32.0]
}

pub(super) fn button_box(r: &Row, y: f32, b: usize) -> Box4 {
    let n = r.buttons.len() as f32;
    let whole = W - 2.0 * PAD - 16.0;
    let w = (whole - (n - 1.0) * 6.0) / n;
    [PAD + 8.0 + b as f32 * (w + 6.0), y + ROW + r.below() - BUTTONS_H + 3.0, w, 30.0]
}

/// Everything that can be used right now, in keyboard order. Controls whose state could not be
/// read are left out. Where two overlap the later one is on top.
pub fn zones(page: Page, s: &State, list: &[Placed], scroll: f32) -> Vec<(Zone, Box4)> {
    let mut z = vec![];
    if page != Page::Main {
        z.push((Zone::Back, [ds::EDGE + 6.0, ds::EDGE + 6.0, 32.0, 32.0]));
        for (n, (r, y, open)) in list.iter().enumerate() {
            let y = LIST_Y + y - scroll;
            let mut add = |zone, b| z.extend(visible(b).map(|b| (zone, b)));
            add(Zone::Row(n), [PAD, y, W - 2.0 * PAD, ROW]);
            if r.has_more() {
                add(Zone::More(n), [W - PAD - 36.0, y, 36.0, ROW]);
            }
            // What opens can be used once it is fully open.
            if *open > 0.0 && *open == r.below() {
                if r.field.is_some() {
                    let f = field_box(y);
                    add(Zone::Field(n), f);
                    add(Zone::Eye(n), [f[0] + f[2] - 34.0, f[1], 34.0, f[3]]);
                }
                for b in 0..r.buttons.len() {
                    add(Zone::Button(n, b), button_box(r, y, b));
                }
            }
        }
        z.push((Zone::Foot, [W - ds::EDGE - 38.0, ds::EDGE + 6.0, 32.0, 32.0]));
        return z;
    }
    if s.wifi.got().is_some() {
        z.push((Zone::WifiMore, tile(0)));
        z.push((Zone::Wifi, switch(tile(0))));
    }
    if s.bluetooth.got().is_some() {
        z.push((Zone::BluetoothMore, tile(1)));
        z.push((Zone::Bluetooth, switch(tile(1))));
    }
    let bar = |y: f32| [TRACK.0 - 6.0, y + 28.0, TRACK.1 - TRACK.0 + 12.0, 30.0];
    if s.brightness.got().is_some() {
        z.push((Zone::Brightness, bar(LIGHT_Y)));
    }
    if s.volume.got().is_some() {
        z.push((Zone::Mute, switch(level(SOUND_Y))));
        z.push((Zone::Volume, bar(SOUND_Y)));
    }
    z.push((Zone::Output, [TRACK.0 - 6.0, SOUND_Y + 6.0, TRACK.1 - TRACK.0 + 12.0, 22.0]));
    z.push((Zone::Tray, foot()[1]));
    z.push((Zone::Settings, foot()[2]));
    z
}

pub fn hit(z: &[(Zone, Box4)], x: f32, y: f32) -> Option<Zone> {
    let on = |z: Zone, b: Box4| match z {
        Zone::Wifi | Zone::Bluetooth | Zone::Mute => (x - b[0] - b[2] / 2.0).hypot(y - b[1] - b[3] / 2.0) <= b[2] / 2.0,
        _ => inside(b, x, y),
    };
    z.iter().rev().find(|(z, b)| on(*z, *b)).map(|(z, _)| *z)
}

/// Height of the panel while it turns from the main page (0) to the list (1).
pub(super) fn height(turn: f32) -> f32 {
    MAIN_H + (H - MAIN_H) * smooth(turn)
}

pub(super) fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Move `v` towards `to` by at most `by`.
pub(super) fn toward(v: f32, to: f32, by: f32) -> f32 {
    v + (to - v).clamp(-by, by)
}

/// Slider position to percent and back.
pub fn percent_at(x: f32) -> u8 {
    ((x - TRACK.0) / (TRACK.1 - TRACK.0) * 100.0).round().clamp(0.0, 100.0) as u8
}
#[cfg(test)]
pub(super) fn x_of(percent: u8) -> f32 {
    TRACK.0 + (TRACK.1 - TRACK.0) * percent.min(100) as f32 / 100.0
}

/// One notch of the wheel or an arrow key, onto the next even step.
pub fn stepped(percent: u8, notches: i32, step: i32) -> u8 {
    let p = percent as i32;
    let on_grid = if notches > 0 { p.div_euclid(step) } else { -(-p).div_euclid(step) };
    ((on_grid + notches) * step).clamp(0, 100) as u8
}
