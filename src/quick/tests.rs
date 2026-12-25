use super::*;
use crate::system::bluetooth::Device;

fn net(name: &str, saved: bool, signal: u32, joined: bool) -> Network {
    let auth = match name {
        "Airport Free" => Auth::Open,
        "Company" => Auth::Other,
        _ => Auth::Wpa2,
    };
    Network {
        name: name.into(),
        ssid: name.into(),
        auth,
        profile: saved.then(|| name.into()),
        signal,
        secure: auth != Auth::Open,
        joined,
    }
}

fn device(name: &str, kind: Kind, connected: bool, paired: bool) -> Device {
    Device { id: name.into(), name: name.into(), kind, connected, paired, audio: paired && kind == Kind::Audio }
}

fn full() -> State {
    State {
        wifi: Read::Got(true),
        network: Some("Home network".into()),
        networks: Read::Got(vec![
            net("Home network", true, 92, true),
            net("Office", true, 64, false),
            net("Cafe Corner", false, 70, false),
            net("Airport Free", false, 40, false),
            net("Neighbour", false, 20, false),
            net("Company", false, 18, false),
            net("A network with a very long name indeed", false, 12, false),
            net("Guest", false, 9, false),
            net("Studio", false, 8, false),
            net("Last one", false, 5, false),
        ]),
        bluetooth: Read::Got(true),
        devices: Read::Got(vec![
            device("My earbuds", Kind::Audio, true, true),
            device("Desk speaker", Kind::Audio, false, true),
            device("Travel mouse", Kind::Mouse, false, true),
            device("New headphones", Kind::Audio, false, false),
        ]),
        brightness: Read::Got(85),
        volume: Read::Got((69, false)),
        output: Some("Headphones (My earbuds)".into()),
        battery: Some((87, true)),
        ..Default::default()
    }
}

fn workers() -> (Workers, std::sync::mpsc::Receiver<Net>, std::sync::mpsc::Receiver<Bt>) {
    let ((net, a), (bt, b)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
    let nobody = std::sync::mpsc::channel().0;
    let (sound, light) = (std::sync::mpsc::channel().0, std::sync::mpsc::channel().0);
    (Workers { sound, light, net, bt, tray: nobody }, a, b)
}

fn rest(p: &mut Panel) {
    while p.step(1.0 / 60.0) {}
}

/// Clicks the middle of a zone, the way the mouse does.
fn click(p: &mut Panel, z: Zone, w: &Workers) -> bool {
    rest(p);
    let b = p.zones().into_iter().find(|(o, _)| *o == z).unwrap_or_else(|| panic!("{z:?} is not there")).1;
    assert_eq!(hit(&p.zones(), b[0] + b[2] / 2.0, b[1] + b[3] / 2.0), Some(z));
    p.act(z, w)
}

fn row_of(p: &Panel, key: &str) -> usize {
    p.rows().iter().position(|r| r.key == key).unwrap()
}

fn try_of(serial: u32, key: &str, phase: Phase) -> Option<Attempt> {
    Some(Attempt { serial, key: key.into(), phase })
}

#[test]
fn zones_stay_inside() {
    let mut p = panel();
    for page in [Page::Main, Page::Networks, Page::Devices] {
        p.show_page(page);
        for key in ["Home network", "Last one", "My earbuds", "Desk speaker"] {
            p.open_row(key, key == "Last one");
            for to in [0.0, 9999.0] {
                p.scroll_to = f32::min(to, p.max_scroll());
                rest(&mut p);
                for (zone, b) in p.zones() {
                    assert!(b[0] >= 0.0 && b[1] >= 0.0 && b[0] + b[2] <= W && b[1] + b[3] <= H, "{zone:?} {b:?}");
                }
            }
        }
    }
}

#[test]
fn a_password_is_asked_for_checked_and_sent() {
    let (w, net, _bt) = workers();
    let mut p = panel();
    p.show_page(Page::Networks);
    let n = row_of(&p, "Cafe Corner");
    click(&mut p, Zone::Row(n), &w);
    assert!(p.ui.asking);
    "short".chars().for_each(|c| p.typed(c));
    click(&mut p, Zone::Button(n, 1), &w);
    assert!(net.try_recv().is_err(), "too short to send");
    assert!(p.rows()[n].warn);
    " enough".chars().for_each(|c| p.typed(c));
    p.key(VK_RETURN, &w);
    assert!(
        matches!(net.try_recv(), Ok(Net::Join(1, n, Some(Secret(p)))) if n.name == "Cafe Corner" && p == "short enough")
    );
    assert!(p.rows()[n].busy);

    // An older picture of things does not undo that.
    p.adopt(full());
    assert!(p.rows()[n].busy);
    // Wrong: asked again, with what was typed still there to correct.
    p.adopt(State { wifi_try: try_of(1, "Cafe Corner", Phase::Asks("Wrong password. Try again".into())), ..full() });
    assert!(
        p.ui.asking
            && p.typed == "short enough"
            && p.rows()[n].note.starts_with("Wrong password")
            && p.rows()[n].field.is_some()
    );
    p.key(VK_RETURN, &w);
    assert!(matches!(net.try_recv(), Ok(Net::Join(2, ..))));
    // The first answer again must not be taken for the second one's.
    p.adopt(State { wifi_try: try_of(1, "Cafe Corner", Phase::Asks("Wrong password. Try again".into())), ..full() });
    assert!(p.rows()[n].busy);
    p.adopt(State { wifi_try: try_of(2, "Cafe Corner", Phase::Done), ..full() });
    assert!(p.ui.open.is_none() && p.typed.is_empty() && p.spark.as_ref().is_some_and(|s| s.key == "Cafe Corner"));
}

#[test]
fn cancelling_stops_the_attempt_and_forgets_the_password() {
    let (w, net, _bt) = workers();
    let mut p = panel();
    p.show_page(Page::Networks);
    let n = row_of(&p, "Neighbour");
    click(&mut p, Zone::Row(n), &w);
    "password".chars().for_each(|c| p.typed(c));
    p.key(VK_RETURN, &w);
    net.try_recv().unwrap();
    click(&mut p, Zone::Button(n, 0), &w);
    assert_eq!(net.try_recv(), Ok(Net::GiveUp));
    assert!(p.typed.is_empty() && !p.ui.asking);
    p.adopt(State { wifi_try: try_of(1, "Neighbour", Phase::Failed("late".into())), ..full() });
    assert!(!p.rows()[n].warn, "a late answer says nothing");
}

#[test]
fn failures_are_shown_and_a_wrong_saved_password_asks() {
    let (w, net, _bt) = workers();
    let mut p = panel();
    p.show_page(Page::Networks);
    let n = row_of(&p, "Office");
    click(&mut p, Zone::Row(n), &w);
    assert!(matches!(net.try_recv(), Ok(Net::Join(1, _, None))));
    p.show_page(Page::Main); // looking elsewhere meanwhile
    p.adopt(State { wifi_try: try_of(1, "Office", Phase::Asks("Wrong password. Try again".into())), ..full() });
    assert!(p.page == Page::Networks && p.ui.asking && p.rows()[n].field.is_some());
    p.key(VK_ESCAPE, &w);
    p.adopt(State { wifi_try: try_of(p.serial, "Office", Phase::Failed("Not in range right now".into())), ..full() });
    assert!(p.rows()[n].warn && p.rows()[n].note == "Not in range right now" && !p.ui.asking && p.hold.is_some());
}

#[test]
fn forgetting_needs_a_second_click() {
    let (w, net, bt) = workers();
    let mut p = panel();
    p.show_page(Page::Networks);
    let n = row_of(&p, "Office");
    click(&mut p, Zone::More(n), &w);
    click(&mut p, Zone::Button(n, 2), &w);
    assert!(net.try_recv().is_err() && p.rows()[n].buttons[2].1 == "Sure?");
    click(&mut p, Zone::Button(n, 2), &w);
    assert_eq!(net.try_recv(), Ok(Net::Forget("Office".into())));

    p.show_page(Page::Devices);
    let n = row_of(&p, "Travel mouse");
    click(&mut p, Zone::Row(n), &w);
    click(&mut p, Zone::Button(n, 0), &w);
    assert!(bt.try_recv().is_err());
    click(&mut p, Zone::Button(n, 0), &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Remove("Travel mouse".into())));
}

#[test]
fn devices_connect_pair_and_answer_questions() {
    let (w, _net, bt) = workers();
    let mut p = panel();
    p.show_page(Page::Devices);
    let n = row_of(&p, "Desk speaker");
    click(&mut p, Zone::Row(n), &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Connect(1, "Desk speaker".into(), true)));
    p.adopt(State { bt_try: try_of(1, "Desk speaker", Phase::Done), ..full() });
    assert!(p.spark.take().is_some());
    // Disconnecting plays no light.
    let n = row_of(&p, "My earbuds");
    click(&mut p, Zone::Row(n), &w);
    click(&mut p, Zone::Button(n, 0), &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Connect(2, "My earbuds".into(), false)));
    p.adopt(State { bt_try: try_of(2, "My earbuds", Phase::Done), ..full() });
    assert!(p.spark.is_none());

    let n = row_of(&p, "New headphones");
    click(&mut p, Zone::Row(n), &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Pair(3, "New headphones".into())));
    let asked = |q| State { bt_try: try_of(3, "New headphones", Phase::Busy), question: Some(q), ..full() };
    p.adopt(asked(Question::Same("123456".into())));
    assert!(p.rows()[n].note.contains("123456") && !p.ui.asking);
    click(&mut p, Zone::Button(n, 1), &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Answer(Some("".into()))));
    p.adopt(State { question: None, ..asked(Question::Code) });
    p.adopt(asked(Question::Code));
    assert!(p.ui.asking);
    "0000".chars().for_each(|c| p.typed(c));
    p.key(VK_RETURN, &w);
    assert_eq!(bt.try_recv(), Ok(Bt::Answer(Some("0000".into()))));
}

#[test]
fn only_the_circle_switches_and_the_rest_leads_on() {
    let z = zones(Page::Main, &full(), &[], 0.0);
    for (n, on, more) in [(0, Zone::Wifi, Zone::WifiMore), (1, Zone::Bluetooth, Zone::BluetoothMore)] {
        let t = tile(n);
        let (x, y, r) = (t[0] + SWITCH.0, t[1] + SWITCH.1, SWITCH.2);
        for (dx, dy) in [(0.0, 0.0), (r - 0.5, 0.0), (0.0, 0.5 - r)] {
            assert_eq!(hit(&z, x + dx, y + dy), Some(on));
        }
        for (px, py) in [
            (x + r + 0.5, y),
            (x + r * 0.8, y + r * 0.8),
            (t[0] + 1.0, t[1] + 1.0),
            (t[0] + 90.0, y),
            (t[0] + t[2] - 5.0, y),
        ] {
            assert_eq!(hit(&z, px, py), Some(more), "{px} {py}");
        }
    }
    assert_eq!(hit(&z, ds::EDGE + TILE_W + ds::GAP / 2.0, 30.0), None);
}

fn panel() -> Panel {
    let mut p = Panel::new(Place {
        x: 0,
        bottom: 0,
        monitor: RECT::default(),
        scale: 1.0,
        look: crate::ui::theme::look_of(&crate::ui::theme::theme_for(false)),
    })
    .unwrap();
    p.adopt(full());
    p.lamps = p.lamp_targets();
    p
}

#[test]
fn a_switch_shows_at_once_and_gives_way_to_the_truth() {
    let mut p = panel();
    p.state.wifi = Read::Got(false);
    p.wanted[0] = Some((false, Instant::now()));
    p.adopt(full());
    assert_eq!(p.state.wifi, Read::Got(false), "an older reading does not undo it");
    p.adopt(State { wifi: Read::Got(false), ..full() });
    assert_eq!(p.wanted[0], None, "Windows agrees");
    p.wanted[0] = Some((false, Instant::now() - PATIENCE - Duration::from_millis(1)));
    p.adopt(full());
    assert_eq!((p.state.wifi.clone(), p.wanted[0]), (Read::Got(true), None), "it never happened");
}

#[test]
fn movement_arrives_and_then_rests() {
    let mut p = panel();
    p.hot = Some(Zone::WifiMore);
    p.show_page(Page::Networks);
    p.scroll_to = p.max_scroll();
    let frames = (0..200).take_while(|_| p.step(1.0 / 60.0)).count();
    assert!((10..60).contains(&frames), "{frames}");
    assert_eq!((p.turn, p.scroll, p.glow.len()), (1.0, p.max_scroll(), 0));
    assert!(!p.step(1.0 / 60.0));
    assert_eq!((height(0.0), height(1.0)), (MAIN_H, H));
}

fn tray() -> State {
    let icon = |(n, name): (usize, &str)| TrayIcon {
        id: n.to_string(),
        name: name.into(),
        picture: Some(crate::system::tray::Picture {
            size: 24,
            px: [[200, 120, 60, 255], [70, 190, 90, 255], [60, 90, 230, 255]][n % 3].repeat(24 * 24),
        }),
        exe: None,
    };
    let names = ["Cloud Drive: up to date", "Lantern Chat", "Music", "Password Keeper", "Screen Recorder"];
    State { tray: Read::Got(Arc::new(names.into_iter().enumerate().map(icon).collect())), ..full() }
}

#[test]
fn tray_icons_are_pressed_and_offer_their_menu() {
    let (mut w, ..) = workers();
    let (tx, asked) = std::sync::mpsc::channel();
    w.tray = tx;
    let mut p = panel();
    assert!(!click(&mut p, Zone::Tray, &w));
    assert!(p.page == Page::Tray && matches!(asked.try_recv(), Ok(Tray::List)));
    p.adopt(tray());
    rest(&mut p);
    assert_eq!((p.rows().len(), p.art.len()), (5, 5));
    let b = p.zones().into_iter().find(|z| z.0 == Zone::Row(1)).unwrap().1;
    assert!(!p.handle(Ev::Right(b[0] + EDGE + 40.0, b[1] + EDGE + 5.0), &w), "the panel waits for the menu");
    assert!(matches!(asked.try_recv(), Ok(Tray::Menu(id, _)) if id == "1"));
    assert!(!click(&mut p, Zone::More(2), &w));
    assert!(matches!(asked.try_recv(), Ok(Tray::Menu(id, _)) if id == "2"));
    assert!(click(&mut p, Zone::Row(3), &w), "the panel is done");
    assert!(matches!(asked.try_recv(), Ok(Tray::Press(id)) if id == "3"));
}

#[test]
fn unread_controls_cannot_be_used() {
    for unread in [
        State::default(),
        State {
            wifi: Read::Missing,
            bluetooth: Read::Missing,
            brightness: Read::Missing,
            volume: Read::Missing,
            ..Default::default()
        },
    ] {
        let z: Vec<Zone> = zones(Page::Main, &unread, &[], 0.0).into_iter().map(|z| z.0).collect();
        assert_eq!(z, [Zone::Output, Zone::Tray, Zone::Settings]);
    }
}

#[test]
fn opening_a_row_moves_only_those_below_it() {
    let mut p = panel();
    p.show_page(Page::Networks);
    rest(&mut p);
    let tops = |p: &Panel| p.placed(Page::Networks).iter().map(|r| r.1).collect::<Vec<_>>();
    let before = tops(&p);
    p.open_row("Office", false);
    rest(&mut p);
    let after = tops(&p);
    assert_eq!(before[..2], after[..2]);
    assert!(before[2..].iter().zip(&after[2..]).all(|(a, b)| (b - a - BUTTONS_H).abs() < 0.01));
    // The last one is scrolled fully into view, with what opens below it.
    p.open_row("Last one", true);
    rest(&mut p);
    let (_, y, open) = p.placed(Page::Networks).pop().unwrap();
    assert!((y + ROW + open - p.scroll - LIST_H).abs() < 0.5 && open == FIELD_H);
    assert_eq!(p.max_scroll(), p.scroll);
}

#[test]
fn location_line_comes_first() {
    let l = rows(Page::Networks, &State { saved_only: true, ..full() }, &Ui::default());
    assert_eq!((l[0].tap, l[1].name.as_str()), (Do::Location, "Home network"));
}

#[test]
fn slider_maps_both_ways() {
    for p in 0..=100 {
        assert_eq!(percent_at(x_of(p)), p);
    }
    assert_eq!((percent_at(-50.0), percent_at(9999.0)), (0, 100));
}

#[test]
fn steps_land_on_the_grid_and_stop_at_the_ends() {
    assert_eq!((stepped(69, 1, 2), stepped(69, -1, 2)), (70, 68));
    assert_eq!((stepped(70, 1, 2), stepped(70, -1, 2)), (72, 68));
    assert_eq!((stepped(88, 1, 5), stepped(88, -1, 5)), (90, 85));
    assert_eq!((stepped(100, 1, 5), stepped(0, -1, 5), stepped(99, 3, 2)), (100, 0, 100));
}

#[test]
fn windows_theme_messages_ask_for_a_theme_refresh() {
    EVENTS.take();
    wndproc(HWND::default(), WM_THEMECHANGED, WPARAM(0), LPARAM(0));
    let events = EVENTS.take();
    assert!(events.len() == 1 && matches!(events[0], Ev::Theme));
}

#[test]
fn a_slider_in_use_ignores_older_readings() {
    let look = crate::ui::theme::look_of(&crate::ui::theme::theme_for(false));
    let mut p = Panel::new(Place { x: 0, bottom: 0, monitor: RECT::default(), scale: 1.0, look }).unwrap();
    p.adopt(full());
    p.state.volume = Read::Got((30, false));
    p.held[1] = Some(Instant::now());
    p.adopt(full());
    assert_eq!(p.state.volume, Read::Got((30, false)));
    p.held[1] = None;
    p.adopt(full());
    assert_eq!(p.state.volume, Read::Got((69, false)));
}

const LWIN: u16 = VK_LWIN.0;
const A: u16 = VK_A.0;

#[test]
fn win_a_is_taken_whole_and_the_windows_key_always_passes() {
    let mut k = KeyWatch::of(VK_A);
    assert_eq!(k.key(LWIN, true, false, false, true), Act::Pass);
    assert_eq!(k.key(A, true, true, false, true), Act::Open);
    assert_eq!(k.key(A, true, true, false, true), Act::Swallow, "repeat opens nothing");
    assert_eq!(k.key(A, false, true, false, true), Act::Swallow);
    assert_eq!(k.key(LWIN, false, true, false, true), Act::Pass);
    assert_eq!(k.key(A, true, false, false, true), Act::Pass, "typing goes on as usual");
    assert_eq!(k.key(A, false, false, false, true), Act::Pass);
}

#[test]
fn win_e_goes_to_the_chosen_file_manager_only() {
    let (mut k, e) = (KeyWatch::of(VK_E), VK_E.0);
    assert_eq!(k.key(e, true, true, false, true), Act::Open);
    assert_eq!(k.key(e, true, true, false, true), Act::Swallow, "repeat opens nothing");
    assert_eq!(k.key(e, false, true, false, false), Act::Swallow);
    assert_eq!(k.key(e, true, false, false, false), Act::Pass, "typing an e");
    assert_eq!(k.key(e, false, false, false, false), Act::Pass);
    assert_eq!(k.key(e, true, true, false, false), Act::Pass, "none chosen: Explorer");
    assert_eq!(k.key(A, true, true, false, true), Act::Pass);
}

#[test]
fn releasing_win_first_leaves_nothing_stuck() {
    let mut k = KeyWatch::of(VK_A);
    assert_eq!(k.key(A, true, true, false, true), Act::Open);
    assert_eq!(k.key(LWIN, false, true, false, true), Act::Pass);
    assert_eq!(k.key(A, true, false, false, true), Act::Swallow, "a repeat types no letter");
    assert_eq!(k.key(A, false, false, false, true), Act::Swallow);
    assert_eq!(k.key(A, true, false, false, true), Act::Pass);
}

#[test]
fn other_shortcuts_and_a_broken_panel_are_left_to_windows() {
    let mut k = KeyWatch::of(VK_A);
    assert_eq!(k.key(A, true, true, true, true), Act::Pass, "Win+Ctrl+A");
    assert_eq!(k.key(A, false, true, true, true), Act::Pass);
    assert_eq!(k.key(A, true, true, false, false), Act::Pass, "panel not usable");
    assert_eq!(k.key(A, false, true, false, false), Act::Pass);
    assert_eq!(k.key(VK_N.0, true, true, false, true), Act::Pass, "Win+N");
}

/// Draws the panel with made-up data and writes raw BGRA to %DOCK_OUT%, showing nothing.
#[test]
#[ignore]
fn quick_offscreen() {
    let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
    for (theme, look) in [
        ("dark", crate::ui::theme::look_of(&crate::ui::theme::theme_for(false))),
        ("light", crate::ui::theme::look_of(&crate::ui::theme::theme_for(true))),
    ] {
        let mut p = Panel::new(Place { x: 0, bottom: 0, monitor: RECT::default(), scale: 1.25, look }).unwrap();
        let save = |p: &mut Panel, name: &str| {
            let t = Instant::now();
            p.render().unwrap();
            println!("{theme} {name}: {:?}", t.elapsed());
            let (w, h) = (p.canvas.w, p.canvas.h);
            std::fs::write(out.join(format!("quick-{theme}-{name}-{w}x{h}.raw")), p.canvas.pixels()).unwrap();
        };
        p.adopt(full());
        p.lamps = [1.0; 2];
        p.glow = vec![(Zone::WifiMore, 1.0)];
        save(&mut p, "01main");
        p.glow.clear();
        p.shown = 0.35;
        save(&mut p, "02opening");
        p.shown = 1.0;
        p.show_page(Page::Networks);
        rest(&mut p);
        p.open_row("Home network", false);
        rest(&mut p);
        save(&mut p, "03joined");
        p.open_row("Cafe Corner", true);
        p.step(0.03);
        save(&mut p, "04halfway");
        rest(&mut p);
        save(&mut p, "05empty");
        "correct horse".chars().for_each(|c| p.typed(c));
        save(&mut p, "06typed");
        p.state.wifi_try = try_of(0, "Cafe Corner", Phase::Asks("Wrong password. Try again".into()));
        p.reveal = true;
        save(&mut p, "07wrong");
        p.state.wifi_try = try_of(0, "Cafe Corner", Phase::Busy);
        p.reveal = false;
        save(&mut p, "08connecting");
        let mut s = full();
        if let Read::Got(l) = &mut s.networks {
            (l[0].joined, l[2].joined, l[2].profile) = (false, true, Some("Cafe Corner".into()));
        }
        p.adopt(State { wifi_try: try_of(0, "Cafe Corner", Phase::Done), ..s.clone() });
        rest(&mut p);
        for (n, t) in [0.06, 0.12, 0.2, 0.3, 0.42].into_iter().enumerate() {
            p.spark.as_mut().unwrap().started = Some(Instant::now() - Duration::from_secs_f32(t));
            save(&mut p, &format!("09light{n}"));
        }
        p.spark = None;
        p.adopt(State {
            wifi_try: try_of(0, "Office", Phase::Failed("Not in range right now".into())),
            reach: Reach::Portal,
            ..s
        });
        save(&mut p, "10failed");
        p.show_page(Page::Devices);
        p.adopt(full());
        rest(&mut p);
        p.open_row("My earbuds", false);
        rest(&mut p);
        save(&mut p, "11devices");
        p.ui.confirm = Some(Do::Remove);
        p.adopt(State {
            bt_try: try_of(0, "New headphones", Phase::Busy),
            question: Some(Question::Same("482913".into())),
            ..full()
        });
        rest(&mut p);
        save(&mut p, "12pairing");
        p.show_page(Page::Tray);
        p.adopt(tray());
        p.hot = Some(Zone::Row(1));
        rest(&mut p);
        save(&mut p, "14tray");
        p.hot = None;
        p.show_page(Page::Main);
        rest(&mut p);
        p.lamps = [0.0; 2];
        p.adopt(State {
            wifi: Read::Missing,
            bluetooth: Read::Got(false),
            brightness: Read::Missing,
            volume: Read::Got((40, true)),
            output: Some("Speakers".into()),
            battery: Some((15, false)),
            ..Default::default()
        });
        save(&mut p, "13unavailable");
    }
}

/// The README's pictures: real app icons, made-up content.
#[test]
#[ignore]
fn showcase_quick() {
    let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let size = (TRAY_ICON * 1.25).round() as usize;
    let icon = |(name, id): (&str, &str)| TrayIcon {
        id: name.into(),
        name: name.into(),
        picture: crate::ui::icons::bare_tile(&format!("shell:AppsFolder\\{id}"), size)
            .map(|t| crate::system::tray::Picture { size: t.size, px: t.px }),
        exe: None,
    };
    let icons = [
        ("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
        ("Tailscale: Connected", "{6D809377-6AF0-444B-8957-A3773F02200E}\\Tailscale\\tailscale-ipn.exe"),
        ("Zoom Workplace", "zoom.us.Zoom Video Meetings"),
        ("OBS Studio", "{6D809377-6AF0-444B-8957-A3773F02200E}\\obs-studio\\bin\\64bit\\obs64.exe"),
        ("PowerToys", "Microsoft.PowerToysWin32"),
    ];
    let state = State {
        network: Some("Hillside 5G".into()),
        networks: Read::Got(vec![
            net("Hillside 5G", true, 92, true),
            net("Hillside", true, 80, false),
            net("Studio Nord", false, 66, false),
            net("NETGEAR-42", false, 48, false),
            net("TP-Link_8F2C", false, 30, false),
            net("Pixel 9", true, 24, false),
            net("DIRECT-LaserJet", false, 12, false),
        ]),
        devices: Read::Got(vec![
            device("WH-1000XM5", Kind::Audio, true, true),
            device("Galaxy Buds3", Kind::Audio, false, true),
            device("MX Master 3S", Kind::Mouse, true, true),
            device("Xbox Controller", Kind::Gamepad, false, true),
        ]),
        brightness: Read::Got(72),
        volume: Read::Got((45, false)),
        output: Some("Headphones (WH-1000XM5)".into()),
        battery: Some((82, false)),
        tray: Read::Got(Arc::new(icons.into_iter().map(icon).filter(|i| i.picture.is_some()).collect())),
        ..full()
    };
    for light in [false, true] {
        let theme = if light { "light" } else { "dark" };
        let look = crate::ui::theme::look_of(&crate::ui::theme::theme_for(light));
        let mut p = Panel::new(Place { x: 0, bottom: 0, monitor: RECT::default(), scale: 1.25, look }).unwrap();
        let save = |p: &mut Panel, name: &str| {
            rest(p);
            p.render().unwrap();
            let (w, h) = (p.canvas.w, p.canvas.h);
            std::fs::write(out.join(format!("quick-{theme}-{name}-{w}x{h}.raw")), p.canvas.pixels()).unwrap();
        };
        p.adopt(state.clone());
        p.lamps = p.lamp_targets();
        save(&mut p, "main");
        p.show_page(Page::Networks);
        p.open_row("Studio Nord", true);
        rest(&mut p);
        "correct horse".chars().for_each(|c| p.typed(c));
        save(&mut p, "wifi");
        p.show_page(Page::Devices);
        p.open_row("WH-1000XM5", false);
        save(&mut p, "bluetooth");
        p.show_page(Page::Tray);
        save(&mut p, "tray");
    }
}
