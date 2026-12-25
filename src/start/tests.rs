use super::*;

/// The menu as it waits in the running dock, for measuring.
pub fn one_kept(look: impl Fn(&str)) {
    let ask = catalog::start(|| {});
    let (monitor, scale) = crate::system::desktop::metrics();
    ask.send(icon_px(scale)).unwrap();
    std::thread::sleep(Duration::from_secs(6));
    look("apps and icons");
    for n in 0..4 {
        let t = Instant::now();
        let mut p = Panel::new(
            Place {
                x: 0,
                bottom: monitor.bottom,
                monitor,
                scale,
                look: crate::ui::theme::look_of(&crate::ui::theme::theme()),
            },
            Some(ask.clone()),
        )
        .unwrap();
        let made = t.elapsed();
        p.adopt_latest();
        p.draw().unwrap();
        let first = t.elapsed();
        p.draw().unwrap();
        println!(
            "{} apps: made in {made:?}, first picture after {first:?}, the next in {:?}",
            p.apps.len(),
            t.elapsed() - first
        );
        look(&format!("menu {n} up"));
        drop(p);
        look("  gone");
        crate::ui::render::forget();
        look("  drawing engine gone");
    }
}

use crate::start::catalog::tests::entry;

const NAMES: [&str; 40] = [
    "7-Zip",
    "Aurora Notes",
    "Atlas",
    "Blender",
    "Bookshelf",
    "Calculator",
    "Camera",
    "Chess",
    "Clock",
    "Code Studio",
    "Contacts",
    "Daybook",
    "Design Studio",
    "Dictionary",
    "File Explorer",
    "Films",
    "Focus Timer",
    "Garden Planner",
    "Harbour",
    "Image Editor",
    "Journal",
    "Kitchen",
    "Lantern Browser",
    "Library",
    "Mail",
    "Maps",
    "Music",
    "Notepad",
    "Orbit",
    "Paint",
    "Photos",
    "Podcasts",
    "Quill",
    "Recipes",
    "Settings",
    "Sketchbook",
    "Terminal",
    "Travel Diary With A Long Name",
    "Voice Recorder",
    "Weather",
];

fn sample() -> (Arc<Vec<Entry>>, Vec<String>) {
    let now = catalog::now();
    let apps: Vec<Entry> = NAMES
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let mut e = match n {
                1 | 9 | 22 | 36 => entry(name, 5, now - n as i64 * 4000, 0),
                18 => entry(name, 0, 0, now - 86400),
                _ => entry(name, 0, 0, 0),
            };
            e.file = (n % 2 == 0).then(|| format!("C:\\{name}.exe"));
            e
        })
        .collect();
    let pins = [22usize, 14, 24, 9, 26, 30, 5, 34, 20, 12, 36, 39, 27, 25, 37, 8]
        .iter()
        .map(|n| apps[*n].id.clone())
        .collect();
    (Arc::new(apps), pins)
}

fn look(light: bool) -> Look {
    crate::ui::theme::look_of(&crate::ui::theme::theme_for(light))
}

fn panel(scale: f32, light: bool) -> Panel {
    let monitor = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    let mut p = Panel::new(Place { x: 960, bottom: 960, monitor, scale, look: look(light) }, None).unwrap();
    let (apps, pins) = sample();
    p.adopt(apps, pins);
    p.user = "Alex Sample".into();
    p.reset();
    settle(&mut p);
    p
}

fn settle(p: &mut Panel) {
    for _ in 0..200 {
        p.advance(1.0 / 60.0);
    }
}

fn type_in(p: &mut Panel, s: &str) {
    s.encode_utf16().for_each(|u| p.letter(u));
}

fn press(p: &mut Panel, k: VIRTUAL_KEY) -> Out {
    p.key(k, false, false)
}

/// Click the middle of a spot, in window pixels like the real thing.
fn click(p: &mut Panel, s: Spot) -> Out {
    let (x, y) = middle(p.box_of(s).unwrap());
    let (x, y) = ((x + EDGE) * p.place.scale, (y + EDGE) * p.place.scale);
    p.handle(Ev::Down(x, y));
    p.handle(Ev::Up(x, y))
}

fn name(p: &Panel, o: &Out) -> String {
    match o {
        Out::Run(Action::App(id, _)) => p.apps.iter().find(|a| a.id == *id).unwrap().name.clone(),
        o => format!("{o:?}"),
    }
}

#[test]
fn everything_lies_inside_and_nothing_overlaps() {
    let mut p = panel(1.0, false);
    for page in [Page::Home, Page::All, Page::Search] {
        if page == Page::Search {
            type_in(&mut p, "a");
        }
        let b = body(page, &p.shape);
        for (n, (s, a)) in b.spots.iter().enumerate() {
            assert!(
                a[0] >= PAD - 0.1 && a[0] + a[2] <= W - PAD + 0.1 && a[1] >= 0.0 && a[1] + a[3] <= b.height,
                "{s:?}"
            );
            for (t, c) in &b.spots[..n] {
                let apart = a[0] + 0.1 >= c[0] + c[2]
                    || c[0] + 0.1 >= a[0] + a[2]
                    || a[1] + 0.1 >= c[1] + c[3]
                    || c[1] + 0.1 >= a[1] + a[3];
                assert!(apart, "{s:?} {t:?}");
            }
        }
    }
    for (s, b) in fixed(Page::All, &p.shape, TALL, true, true) {
        assert!(b[0] >= 0.0 && b[0] + b[2] <= W && b[1] >= 0.0 && b[1] + b[3] <= TALL, "{s:?} {b:?}");
    }
}

#[test]
fn every_pin_and_recent_app_opens_what_it_shows() {
    let mut p = panel(1.25, false);
    for n in 0..p.pinned.len() {
        let want = p.apps[p.pinned[n]].name.clone();
        let got = click(&mut p, Spot::Pin(n));
        assert_eq!(name(&p, &got), want);
    }
    assert_eq!(p.apps[p.recent[0]].name, "Harbour", "the new one comes first");
    let got = click(&mut p, Spot::Recent(0));
    assert_eq!(name(&p, &got), "Harbour");
}

#[test]
fn a_scrolled_page_hits_what_is_seen() {
    let mut p = panel(1.0, false);
    assert_eq!(click(&mut p, Spot::AllApps), Out::Stay);
    assert_eq!(p.page, Page::All);
    settle(&mut p);
    p.handle(Ev::Wheel(-120 * 50));
    assert_eq!(p.scroll_to, p.max_scroll());
    settle(&mut p);
    let got = click(&mut p, Spot::App(39));
    assert_eq!(name(&p, &got), "Weather");
    // Things scrolled out of view cannot be hit through the header or footer.
    assert_eq!(p.hit(PAD + 60.0, BODY_Y + 10.0), None);
    let v = view(Page::All, p.h);
    assert!(!matches!(p.hit(300.0, v[1] + v[3] + 5.0), Some(Spot::App(_))));
    click(&mut p, Spot::Letter(0));
    assert_eq!(p.scroll_to, 0.0);
    click(&mut p, Spot::Back);
    assert_eq!(p.page, Page::Home);
}

#[test]
fn typing_searches_at_once_and_enter_opens_the_best() {
    let mut p = panel(1.0, false);
    type_in(&mut p, "calc");
    assert_eq!((p.page, p.cur), (Page::Search, Some(Spot::Hit(0))));
    let got = press(&mut p, VK_RETURN);
    assert_eq!(name(&p, &got), "Calculator");
    press(&mut p, VK_ESCAPE);
    assert_eq!((p.page, p.edit.text.len()), (Page::Home, 0));
    assert_eq!(press(&mut p, VK_ESCAPE), Out::Close);
    // Settings and the last row lead elsewhere.
    type_in(&mut p, "wallpaper");
    assert_eq!(press(&mut p, VK_RETURN), Out::Run(Action::Open("ms-settings:personalization-background".into())));
    press(&mut p, VK_ESCAPE);
    type_in(&mut p, "zz é&q");
    assert_eq!(p.hits, [Hit::Windows]);
    assert_eq!(press(&mut p, VK_RETURN), Out::Run(Action::Open("ms-search://query=zz%20%C3%A9%26q".into())));
}

#[test]
fn windows_theme_messages_ask_for_a_theme_refresh() {
    EVENTS.take();
    wndproc(HWND::default(), WM_SETTINGCHANGE, WPARAM(0), LPARAM(0));
    let events = EVENTS.take();
    assert!(events.len() == 1 && matches!(events[0], Ev::Theme));
}

#[test]
fn searching_on_stays_in_sight_and_settings_come_once() {
    let mut p = panel(1.0, false);
    for q in ["s", "st", "c", "a", "no", "p", "di", "t"] {
        press(&mut p, VK_ESCAPE);
        type_in(&mut p, q);
        assert!(p.max_scroll() <= 0.0, "{q}: {:?}", p.shape.hits);
        assert_eq!(p.hits.last(), Some(&Hit::Windows));
        assert!(!p.hits.contains(&Hit::Setting(0)));
    }
}

#[test]
fn administrators_only_get_programs() {
    let mut p = panel(1.0, false);
    type_in(&mut p, "file explorer");
    assert_eq!(p.key(VK_RETURN, true, true), Out::Run(Action::App("id.File Explorer".into(), true)));
    press(&mut p, VK_ESCAPE);
    type_in(&mut p, "calculator"); // has no file of its own
    assert_eq!(p.key(VK_RETURN, true, true), Out::Run(Action::App("id.Calculator".into(), false)));
}

#[test]
fn arrows_walk_the_grid() {
    let mut p = panel(1.0, false);
    let mut go = |k| {
        press(&mut p, k);
        p.cur
    };
    assert_eq!(go(VK_DOWN), Some(Spot::Pin(0)));
    assert_eq!(go(VK_RIGHT), Some(Spot::Pin(1)));
    assert_eq!(go(VK_DOWN), Some(Spot::Pin(7)));
    assert_eq!(go(VK_DOWN), Some(Spot::Pin(13)));
    assert_eq!(go(VK_DOWN), Some(Spot::Recent(0)));
    assert_eq!(go(VK_UP), Some(Spot::Pin(12)));
    assert_eq!(go(VK_LEFT), Some(Spot::Pin(11)));
    assert_eq!(go(VK_UP), Some(Spot::Pin(5)));
    assert_eq!(go(VK_UP), Some(Spot::AllApps));
    assert_eq!(go(VK_UP), None);
}

#[test]
fn keys_reach_everything_and_come_back() {
    let mut p = panel(1.0, false);
    // Down to the very bottom, then up to the search box.
    for _ in 0..12 {
        press(&mut p, VK_DOWN);
    }
    assert_eq!(p.cur, Some(Spot::User));
    press(&mut p, VK_RIGHT);
    assert_eq!(p.cur, Some(Spot::Power));
    for _ in 0..12 {
        press(&mut p, VK_UP);
    }
    assert_eq!(p.cur, None);
    // Right goes through every app without leaving any out.
    click(&mut p, Spot::AllApps);
    press(&mut p, VK_DOWN);
    for n in 0..NAMES.len() {
        assert_eq!(p.cur, Some(Spot::App(n)));
        let (b, v) = (p.body().spots[n].1, view(Page::All, p.h));
        assert!(b[1] >= p.scroll_to && b[1] + b[3] <= p.scroll_to + v[3], "kept in view");
        press(&mut p, VK_RIGHT);
    }
    assert_eq!(p.cur, Some(Spot::User));
    // Tab goes round.
    press(&mut p, VK_ESCAPE);
    let mut seen = vec![];
    for _ in 0..6 {
        press(&mut p, VK_TAB);
        seen.push(p.cur);
    }
    assert_eq!(
        seen,
        [Some(Spot::AllApps), Some(Spot::Pin(0)), Some(Spot::Recent(0)), Some(Spot::User), Some(Spot::Power), None]
    );
    p.key(VK_TAB, false, true);
    assert_eq!(p.cur, Some(Spot::Power));
}

#[test]
fn enter_ignores_what_merely_lies_under_the_pointer() {
    let mut p = panel(1.0, false);
    let (x, y) = middle(p.box_of(Spot::Pin(2)).unwrap());
    p.handle(Ev::Move(x + EDGE, y + EDGE));
    assert_eq!(p.cur, None, "the pointer was there already");
    p.handle(Ev::Move(x + EDGE + 1.0, y + EDGE));
    assert_eq!(p.cur, Some(Spot::Pin(2)));
    assert_eq!(press(&mut p, VK_RETURN), Out::Stay);
}

#[test]
fn power_asks_twice_for_what_ends_the_session() {
    let mut p = panel(1.0, false);
    click(&mut p, Spot::Power);
    assert_eq!(click(&mut p, Spot::Off(0)), Out::Run(Action::Power(Power::Lock)));
    for (n, (kind, ..)) in POWER.iter().enumerate().skip(2) {
        assert_eq!(click(&mut p, Spot::Off(n)), Out::Stay);
        assert_eq!(click(&mut p, Spot::Off(n)), Out::Stay, "a double click");
        p.armed = Some((*kind, Instant::now() - Duration::from_secs(1)));
        assert_eq!(click(&mut p, Spot::Off(n)), Out::Run(Action::Power(*kind)));
    }
    // One asked about, another clicked: that one asks too.
    click(&mut p, Spot::Off(3));
    assert_eq!(click(&mut p, Spot::Off(4)), Out::Stay);
    // Waiting too long, moving on by key, or closing the menu forgets it.
    p.armed = Some((Power::ShutDown, Instant::now() - Duration::from_secs(5)));
    assert_eq!(click(&mut p, Spot::Off(4)), Out::Stay);
    press(&mut p, VK_UP);
    press(&mut p, VK_DOWN);
    assert_eq!(press(&mut p, VK_RETURN), Out::Stay);
    press(&mut p, VK_ESCAPE);
    assert!(!p.power && p.armed.is_none());
    // A click beside it closes it and does nothing else.
    click(&mut p, Spot::Power);
    assert_eq!(click(&mut p, Spot::Pin(0)), Out::Stay);
    assert!(!p.power);
}

#[test]
fn pins_change_from_the_menu() {
    let mut p = panel(1.0, false);
    let labels = |p: &Panel, id: &str| {
        p.app_menu(id)
            .0
            .into_iter()
            .map(|r| if let Row::Item(t, _) = r { t } else { String::new() })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&p, "id.Harbour"),
        ["Open", "Run as administrator", "Open file location", "Pin to Start", "Pin to dock", "Uninstall"]
    );
    assert_eq!(labels(&p, "id.Calculator"), ["Open", "Move to front", "Unpin from Start", "Pin to dock", "Uninstall"]);
    p.choose("id.Calculator", Choice::First);
    assert_eq!(p.apps[p.pinned[0]].name, "Calculator");
    p.choose("id.Calculator", Choice::Pin);
    p.choose("id.Harbour", Choice::Pin);
    assert!(!p.pins.contains(&"id.Calculator".to_string()) && p.apps[*p.pinned.last().unwrap()].name == "Harbour");
    assert!(p.recent.iter().all(|n| p.apps[*n].name != "Harbour"));
    let (x, y) = middle(p.box_of(Spot::Pin(0)).unwrap());
    assert!(matches!(p.handle(Ev::Right(x + EDGE, y + EDGE)), Out::Menu(..)));
    assert_eq!(p.handle(Ev::Right(EDGE + 300.0, EDGE + 30.0)), Out::Stay);
}

#[test]
fn text_edits_like_a_text_box() {
    let mut e = Edit::default();
    e.insert(" visual studio\n");
    assert_eq!(e.string(), "visual studio");
    e.delete(true, true);
    assert_eq!(e.string(), "visual ");
    e.go(0);
    e.delete(false, false);
    e.insert("V");
    assert_eq!((e.string().as_str(), e.caret), ("Visual ", 1));
    e.all = true;
    e.insert("x");
    assert_eq!((e.string().as_str(), e.caret, e.all), ("x", 1, false));
    e.go(9);
    e.delete(true, false);
    e.delete(true, false);
    assert!(e.text.is_empty());
    let mut p = panel(1.0, false);
    type_in(&mut p, "😀"); // two halves, one character
    assert_eq!(p.edit.text, ['😀']);
}

#[test]
fn motion_comes_to_rest() {
    let mut p = panel(1.0, false);
    let rests = |p: &mut Panel| {
        settle(p);
        p.caret = p.typed_at.elapsed().as_millis() % 1060 < 560;
        !p.advance(1.0 / 60.0)
    };
    assert!(rests(&mut p));
    type_in(&mut p, "st");
    assert!(p.advance(1.0 / 60.0) && rests(&mut p));
    p.closing = true;
    let frames = (0..100).take_while(|_| p.advance(1.0 / 60.0) && p.open > 0.0).count();
    assert!((5..=9).contains(&frames), "{frames}");
}

#[test]
fn a_low_screen_gets_a_lower_menu() {
    let low = Place {
        x: 640,
        bottom: 480,
        monitor: RECT { left: 0, top: 0, right: 1280, bottom: 600 },
        scale: 1.0,
        look: look(false),
    };
    let mut p = Panel::new(low, None).unwrap();
    let (apps, pins) = sample();
    p.adopt(apps, pins);
    assert!(p.h <= 480.0 && p.max_scroll() > 0.0);
    for _ in 0..5 {
        press(&mut p, VK_DOWN);
    }
    assert!(p.scroll_to > 0.0);
}

/// Draws the menu with made-up apps and writes raw BGRA to %DOCK_OUT%, showing nothing:
/// cargo test --release start_offscreen -- --ignored --nocapture
#[test]
#[ignore]
fn start_offscreen() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
    let tint = |n: usize| -> Arc<crate::ui::icons::Tile> {
        let size = icon_px(1.25);
        let h = n as f32 * 0.61;
        let col = |k: f32| (((h + k) * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 150.0 + 70.0;
        let px = (0..size * size)
            .flat_map(|i| {
                let v = 1.12 - 0.35 * (i / size) as f32 / size as f32;
                [
                    (col(0.0) * v).min(255.0) as u8,
                    (col(0.33) * v).min(255.0) as u8,
                    (col(0.66) * v).min(255.0) as u8,
                    255,
                ]
            })
            .collect();
        Arc::new(crate::ui::icons::rounded(crate::ui::icons::Tile { size, px }))
    };
    for light in [false, true] {
        let theme = if light { "light" } else { "dark" };
        let t = Instant::now();
        let mut p = panel(1.25, light);
        let (apps, pins) = sample();
        let apps: Vec<Entry> =
            apps.iter().enumerate().map(|(n, a)| Entry { icon: Some(tint(n)), ..a.clone() }).collect();
        p.adopt(Arc::new(apps), pins);
        println!("{theme} made in {:?}", t.elapsed());
        let save = |p: &mut Panel, name: &str| {
            p.caret = true;
            p.draw().unwrap();
            let (w, h) = (p.canvas.w, p.canvas.h);
            std::fs::write(out.join(format!("start-{theme}-{name}-{w}x{h}.raw")), p.canvas.pixels()).unwrap();
        };
        // From the call to the first frame, twice: icons are uploaded the first time.
        for round in ["first", "again"] {
            let t = Instant::now();
            p.reset();
            p.advance(1.0 / 60.0);
            p.draw().unwrap();
            println!("{theme} {round} opening, first frame ready in {:?}", t.elapsed());
        }
        let timed = |p: &mut Panel, what: &str, frames: usize, name: &str| {
            let (mut worst, mut all) = (Duration::ZERO, Duration::ZERO);
            for n in 0..frames {
                let t = Instant::now();
                p.advance(1.0 / 60.0);
                p.draw().unwrap();
                (worst, all) = (worst.max(t.elapsed()), all + t.elapsed());
                if !name.is_empty() && n < 12 {
                    save(p, &format!("{name}{n:02}"));
                }
            }
            println!("{theme} {what}: {:?} average, {worst:?} worst", all / frames as u32);
        };
        p.reset();
        timed(&mut p, "opening", 14, "a-open");
        settle(&mut p);
        p.key(VK_DOWN, false, false);
        settle(&mut p);
        save(&mut p, "b-home");
        timed(&mut p, "resting", 30, "");
        p.act(Spot::AllApps);
        timed(&mut p, "to all apps", 12, "c-all");
        p.scroll_by(900.0);
        timed(&mut p, "scrolling", 30, "");
        settle(&mut p);
        save(&mut p, "d-scrolled");
        p.act(Spot::Back);
        settle(&mut p);
        type_in(&mut p, "s");
        timed(&mut p, "to results", 12, "e-find");
        type_in(&mut p, "t");
        timed(&mut p, "new results", 12, "f-more");
        settle(&mut p);
        save(&mut p, "g-results");
        p.key(VK_ESCAPE, false, false);
        type_in(&mut p, "nothing like it");
        settle(&mut p);
        save(&mut p, "h-none");
        p.key(VK_ESCAPE, false, false);
        settle(&mut p);
        p.act(Spot::Power);
        p.act(Spot::Off(4));
        p.cur = Some(Spot::Off(3));
        settle(&mut p);
        save(&mut p, "i-power");
        let (rows, _) = p.app_menu("id.Harbour");
        let mut m = menu::Menu::new(&rows, p.menu_look(), 1.25).unwrap();
        m.draw(Some(1)).unwrap();
        let c = m.canvas();
        std::fs::write(out.join(format!("start-{theme}-j-menu-{}x{}.raw", c.w, c.h)), c.pixels()).unwrap();
    }
}

/// The README's pictures: real app icons, made-up content.
#[test]
#[ignore]
fn showcase_start() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
    let now = catalog::now();
    let list = [
        ("Google Chrome", "Chrome", 0),
        ("Visual Studio Code", "Microsoft.VisualStudioCode", 0),
        ("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", 0),
        ("File Explorer", "Microsoft.Windows.Explorer", 0),
        ("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", 0),
        ("Settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", 0),
        ("Word", "Microsoft.Office.WINWORD.EXE.15", 0),
        ("Excel", "Microsoft.Office.EXCEL.EXE.15", 0),
        ("PowerPoint", "Microsoft.Office.POWERPNT.EXE.15", 0),
        ("OneNote", "Microsoft.Office.ONENOTE.EXE.15", 0),
        ("Zoom Workplace", "zoom.us.Zoom Video Meetings", 0),
        ("PowerToys", "Microsoft.PowerToysWin32", 0),
        ("Copilot", "Microsoft.MicrosoftOfficeHub_8wekyb3d8bbwe!Microsoft.MicrosoftOfficeHub", 0),
        ("OBS Studio", "{6D809377-6AF0-444B-8957-A3773F02200E}\\obs-studio\\bin\\64bit\\obs64.exe", 0),
        ("VLC media player", "{6D809377-6AF0-444B-8957-A3773F02200E}\\VideoLAN\\VLC\\vlc.exe", 0),
        ("Microsoft Store", "Microsoft.WindowsStore_8wekyb3d8bbwe!App", 0),
        ("Camera", "Microsoft.WindowsCamera_8wekyb3d8bbwe!App", 0),
        ("Clock", "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App", 0),
        ("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App", 6),
        ("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", 25),
        ("Snipping Tool", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App", 70),
        ("Postman", "com.squirrel.Postman.Postman", 190),
        ("Oracle VirtualBox", "{6D809377-6AF0-444B-8957-A3773F02200E}\\Oracle\\VirtualBox\\VirtualBox.exe", 1500),
        ("Visual Studio", "VisualStudio.15245ff4", 1600),
    ];
    let apps: Vec<Entry> = list
        .iter()
        .map(|(name, id, ago)| {
            let mut e = entry(name, 3, if *ago > 0 { now - ago * 60 } else { 0 }, 0);
            e.icon = crate::ui::icons::app_tile(&format!("shell:AppsFolder\\{id}"), icon_px(1.25)).map(Arc::new);
            assert!(e.icon.is_some(), "{name}");
            e
        })
        .collect();
    let pins: Vec<String> = apps[..18].iter().map(|a| a.id.clone()).collect();
    let apps = Arc::new(apps);
    for light in [false, true] {
        let theme = if light { "light" } else { "dark" };
        let mut p = panel(1.25, light);
        p.adopt(apps.clone(), pins.clone());
        p.user = "Alex Morgan".into();
        let save = |p: &mut Panel, name: &str| {
            p.caret = true;
            settle(p);
            p.draw().unwrap();
            let (w, h) = (p.canvas.w, p.canvas.h);
            std::fs::write(out.join(format!("start-{theme}-{name}-{w}x{h}.raw")), p.canvas.pixels()).unwrap();
        };
        p.reset();
        save(&mut p, "home");
        type_in(&mut p, "vis");
        save(&mut p, "results");
    }
}
