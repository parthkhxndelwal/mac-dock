use super::notes::shake;
use super::*;

/// A sender's photo: a 24-bit bitmap file, wider than high.
fn sample_photo() -> toast::Photo {
    let (w, h) = (160usize, 120usize);
    let mut f = b"BM".to_vec();
    for v in [54 + w * h * 3, 0, 54, 40, w, h, 1 | 24 << 16, 0, w * h * 3, 0, 0, 0, 0] {
        f.extend((v as u32).to_le_bytes());
    }
    for y in 0..h {
        for x in 0..w {
            let face =
                (x as f32 - 80.0).hypot(y as f32 - 66.0) < 26.0 || (x as f32 - 80.0).hypot(y as f32 + 4.0) < 44.0;
            f.extend(if face { [150, 190, 235] } else { [150 + (y / 2) as u8, 110, 60 + (x / 2) as u8] });
        }
    }
    toast::Photo { file: std::sync::Arc::new(f), round: true }
}

#[test]
fn photos_become_circles() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let t = icons::circle(icons::photo(&sample_photo().file, 45).unwrap());
    assert_eq!((t.size, t.px.len()), (45, 45 * 45 * 4));
    let alpha = |x: usize, y: usize| t.px[(y * 45 + x) * 4 + 3];
    assert_eq!((alpha(0, 0), alpha(44, 44), alpha(22, 22)), (0, 0, 255));
    assert!(alpha(0, 22) > 200 && alpha(22, 44) > 200);
    assert!(icons::photo(b"not a picture", 45).is_none());
}

/// What each part costs, in a process of its own: cargo test --release memory_by_part -- --ignored --nocapture
#[test]
#[ignore]
fn memory_by_part() {
    use windows::Win32::System::ProcessStatus::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    let last = std::cell::Cell::new((0.0, 0.0, 0.0));
    fn own() -> f64 {
        let mut m =
            PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, m.cb).unwrap() };
        m.PrivateUsage as f64 / 1048576.0
    }
    let say = |what: &str| {
        std::thread::sleep(Duration::from_millis(300));
        let mut m =
            PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, m.cb).unwrap() };
        let mb = |n: usize| n as f64 / 1048576.0;
        let now = (mb(m.PrivateUsage), mb(m.PrivateWorkingSetSize), mb(m.WorkingSetSize));
        let l = last.replace(now);
        println!(
            "{what:<28} reserved {:6.1} ({:+5.1})  own {:6.1} ({:+5.1})  total {:6.1} ({:+5.1})",
            now.0,
            now.0 - l.0,
            now.1,
            now.1 - l.1,
            now.2,
            now.2 - l.2
        );
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        say("nothing yet");
        let draw = |c: &Canvas| {
            c.begin().unwrap();
            c.round(rect(0.0, 0.0, 50.0, 50.0), 9.0, (1.0, 1.0, 1.0, 1.0), None);
            c.text("Hello", &c.head, rect(0.0, 0.0, 90.0, 30.0), (0.0, 0.0, 0.0, 1.0));
            c.end().unwrap();
        };
        let a = Canvas::new(1600, 172, 1.25).unwrap();
        draw(&a);
        say("one canvas (dock)");
        let b = Canvas::new(825, 805, 1.25).unwrap();
        draw(&b);
        say("second canvas (Start size)");
        let t = icons::app_tile("C:\\Windows\\explorer.exe", 58);
        say("one icon");
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut d = Dock::new(h).unwrap();
        say("whole dock");
        while d.intro.is_some() {
            d.paint();
        }
        say("after its opening animation");
        for _ in 0..60 {
            d.paint();
        }
        say("after 60 more frames");
        std::thread::scope(|t| {
            t.spawn(|| start::tests::one_kept(|w| println!("  {w}: {:.1} reserved", own())));
        });
        say("Start menu gone");
        let ask = ();
        let p = media::start(58, || {});
        std::thread::sleep(Duration::from_secs(3));
        say(&format!(
            "music ({})",
            if media::LATEST.lock().unwrap().is_some() { "with a track" } else { "nothing on" }
        ));
        weather::start("London".into(), || {});
        std::thread::sleep(Duration::from_secs(4));
        say("weather");
        notify::start(|| {});
        std::thread::sleep(Duration::from_secs(2));
        say("notifications");
        drop((b, ask, p, t));
        say("second canvas dropped");
        tidy(false);
        say("heaps tidied");
        tidy(true);
        say("and start-up pages returned");
    }
}

#[test]
fn the_answer_button_shakes_then_rests() {
    let all: Vec<f32> = (0..300).map(|n| shake(n as f32 * 0.005)).collect();
    assert!(all.iter().cloned().fold(0.0, f32::max) > 0.8 && all.iter().cloned().fold(0.0, f32::min) < -0.8);
    assert!(all[170..].iter().all(|v| *v == 0.0) && shake(1.5 * 4.0).abs() < 0.01);
}

#[test]
fn windows_theme_messages_ask_for_a_theme_refresh() {
    for message in [WM_SETTINGCHANGE, WM_THEMECHANGED] {
        EVENTS.take();
        wndproc(HWND::default(), message, WPARAM(0), LPARAM(0));
        let events = EVENTS.take();
        assert!(events.len() == 1 && matches!(events[0], Ev::Theme));
    }
}

/// Do the real sources answer? Prints no titles: cargo test sources -- --ignored --nocapture
#[test]
#[ignore]
fn sources() {
    weather::start("London".into(), || {});
    let _player = media::start(58, || {});
    std::thread::sleep(Duration::from_secs(6));
    println!("weather: {:?}", weather::LATEST.lock().unwrap());
    match &*media::LATEST.lock().unwrap() {
        Some(t) => println!(
            "media: playing={} art={} length={}s progress={:?}",
            t.playing,
            t.art.is_some(),
            t.time.length / 10_000_000,
            t.time.progress(t.playing, media::now())
        ),
        None => println!("media: no session"),
    }
}

/// Paints into a window that is never shown and writes raw BGRA to %DOCK_OUT%:
/// cargo test --release offscreen -- --ignored --nocapture
#[test]
#[ignore]
fn offscreen() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut d = Dock::new(h).unwrap();
        for i in &d.items {
            println!("{:?} {} windows={} icon={}", i.kind as u8, i.name, i.windows.len(), d.bitmap(i).is_some());
        }
        let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
        let save = |d: &mut Dock, name: &str| {
            let f = out.join(format!("{name}-{}x{}.raw", d.canvas.w, d.canvas.h));
            std::fs::write(f, d.canvas.pixels()).unwrap();
        };
        // Made-up widget data: nothing real is fetched or shown here.
        let day = |name, sky, high| weather::Day { name, sky, high };
        d.weather = Some(Weather {
            city: "London".into(),
            now: 26,
            sky: Sky::Rain,
            days: vec![day("Fri", Sky::Rain, 30), day("Sat", Sky::Partly, 28), day("Sun", Sky::Storm, 24)],
        });
        let time = media::Timeline { position: 70, length: 100, updated: 0, rate: 1.0 };
        d.track = Some(Track {
            title: "Music name".into(),
            artist: "Artist".into(),
            app: "x".into(),
            playing: true,
            time,
            art: Some(std::sync::Arc::new(icons::launchpad_tile(58))),
        });
        d.battery = Some((57, false));
        d.load_art();
        let sample = |n: usize| {
            let names = [
                "notepad.exe",
                "cmd.exe",
                "taskmgr.exe",
                "charmap.exe",
                "mspaint.exe",
                "regedit.exe",
                "write.exe",
                "calc.exe",
            ];
            let dir = std::env::var("WINDIR").unwrap();
            names
                .iter()
                .cycle()
                .take(n)
                .enumerate()
                .map(|(k, f)| {
                    let mut a = [format!("{dir}\\System32\\{f}"), format!("{dir}\\{f}")]
                        .iter()
                        .find_map(|p| apps::describe(p))
                        .or_else(|| apps::describe(&format!("{dir}\\explorer.exe")))
                        .unwrap();
                    a.id.exe = format!("sample{k}");
                    a
                })
                .collect::<Vec<_>>()
        };
        // Pretend apps only, so real windows never end up in the pictures.
        let show = |d: &mut Dock, n: usize| {
            d.pins = sample(n);
            d.refresh();
            d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
            for i in d.items.iter_mut().filter(|i| i.kind == Kind::App).step_by(2) {
                i.windows = vec![1];
            }
            let w = d.arrange(&Pointer::NONE).w + d.px(320.0);
            d.canvas.set_width(w as i32).unwrap();
        };
        show(&mut d, 8);
        let (mut worst, mut total) = (Duration::ZERO, Duration::ZERO);
        for n in 0..75 {
            let ago = Duration::from_secs_f32(n as f32 * 0.0075);
            if let Some(i) = &mut d.intro {
                i.started = Instant::now().checked_sub(ago);
            }
            let t = Instant::now();
            d.paint();
            let took = t.elapsed();
            if n > 0 {
                (worst, total) = (worst.max(took), total + took);
            }
            save(&mut d, &format!("intro{n:02}"));
        }
        println!("intro: {:?} average, {worst:?} worst", total / 74);
        assert!(d.intro.is_none());
        let shots = |d: &mut Dock, name: &str| {
            d.hover = false;
            d.amount = 0.0;
            d.paint();
            save(d, &format!("{name}-rest"));
            d.hover = true;
            let at = |d: &Dock, kind: Kind, dx: f32| {
                let c = &d.plan.cells[d.items.iter().position(|i| i.kind == kind).unwrap()];
                (c.x + c.w * dx, d.top() + c.y + c.h / 2.0)
            };
            d.mouse = at(d, Kind::App, 0.5);
            let t = Instant::now();
            for _ in 0..60 {
                d.last_frame = Instant::now() - Duration::from_millis(30);
                d.paint();
            }
            println!(
                "{name}: {:?} per frame at {}x{}, panel {} px",
                t.elapsed() / 60,
                d.canvas.w,
                d.canvas.h,
                d.plan.w
            );
            save(d, &format!("{name}-hover"));
            d.mouse = at(d, Kind::Music, 0.8);
            assert_eq!(d.hot_button(), Some(1));
            for _ in 0..60 {
                d.last_frame = Instant::now() - Duration::from_millis(30);
                d.paint();
            }
            save(d, &format!("{name}-music"));
        };
        shots(&mut d, "grid");
        show(&mut d, 5);
        shots(&mut d, "row");
        d.battery = Some((12, false));
        d.theme = Theme {
            panel: (0.90, 0.90, 0.92, 0.97),
            border: (1.0, 1.0, 1.0, 0.7),
            ink: (0.1, 0.1, 0.12, 1.0),
            label: (0.97, 0.97, 0.98, 0.97),
            card: (1.0, 1.0, 1.0, 0.80),
            card_edge: (0.0, 0.0, 0.0, 0.07),
        };
        d.track.as_mut().unwrap().playing = false;
        d.track.as_mut().unwrap().art = None;
        d.load_art();
        let days = [Sky::Clear, Sky::Snow, Sky::Fog];
        d.weather.as_mut().unwrap().days.iter_mut().zip(days).for_each(|(d, s)| d.sky = s);
        shots(&mut d, "light");
        d.battery = Some((100, true));
        d.theme = theme();
        shots(&mut d, "charging");
        for light in [false, true] {
            d.theme = theme_for(light);
            d.hover = false;
            for (n, (title, body)) in
                [("Asha Verma", "The train is late, I will be there around seven instead"), ("Calculator", "")]
                    .into_iter()
                    .enumerate()
            {
                d.note = None;
                d.show_note(
                    notify::Note {
                        title: title.into(),
                        body: body.into(),
                        app: "Calculator".into(),
                        aumid: if n == 0 { "Microsoft.PowerShell_8wekyb3d8bbwe!App".into() } else { String::new() },
                        // The second is an app that sends a photo and has registered an icon of its own.
                        photo: (n == 1).then(sample_photo),
                        buttons: vec![],
                    },
                    0.0,
                    layout::NOTE_W,
                );
                d.refresh();
                d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
                for f in 0..40 {
                    d.last_frame = Instant::now() - Duration::from_millis(16);
                    d.paint();
                    if n == 0 && [2, 5, 9].contains(&f) {
                        save(&mut d, &format!("note-{light}-f{f:02}"));
                    }
                }
                assert_eq!(d.note.as_ref().unwrap().open, 1.0);
                save(&mut d, &format!("note-{light}-{n}"));
            }
            let c = d.plan.cells[d.items.len() - 1];
            d.mouse = (c.x + layout::NOTE_CLOSE.0 * d.scale, d.top() + c.y + CARD_H / 2.0 * d.scale);
            assert!(d.on_close());
            d.click_note();
            assert!(d.note.as_ref().unwrap().leaving);
            d.note = None;
            d.refresh();
            d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
        }
        for (light, alarm) in [(false, false), (false, true), (true, false), (true, true)] {
            d.theme = theme_for(light);
            d.hover = false;
            let buttons = if alarm { ["Snooze", "Dismiss"] } else { ["Answer", "Decline"] }.map(String::from).to_vec();
            d.show_note(
                notify::Note {
                    title: if alarm { "Timer done" } else { "Asha Verma" }.into(),
                    body: if alarm { "10 minutes" } else { "Incoming video call" }.into(),
                    app: "Phone".into(),
                    aumid: "Microsoft.PowerShell_8wekyb3d8bbwe!App".into(),
                    photo: (!alarm).then(sample_photo),
                    buttons,
                },
                0.0,
                layout::CALL_W,
            );
            d.refresh();
            d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
            for _ in 0..60 {
                d.last_frame = Instant::now() - Duration::from_millis(16);
                d.paint();
            }
            for n in 0..4 {
                d.born = Instant::now() - Duration::from_millis([1200, 3390, 6430, 480][n as usize]);
                let t = Instant::now();
                d.paint();
                println!("ringing frame: {:?}", t.elapsed());
                save(&mut d, &format!("note-{light}-call{alarm}-t{n}"));
            }
            let still = d.plan.cells[d.items.len() - 1];
            d.mouse = (still.x + still.w - 32.0 * d.scale, d.top() + still.y + CARD_H / 2.0 * d.scale);
            d.hover = true;
            for _ in 0..40 {
                d.last_frame = Instant::now() - Duration::from_millis(16);
                d.paint();
            }
            save(&mut d, &format!("note-{light}-call{alarm}-hover"));
            let c = d.plan.cells[d.items.len() - 1];
            d.mouse = (c.x + c.w - 32.0 * d.scale, d.top() + c.y + CARD_H / 2.0 * d.scale);
            assert_eq!(d.on_call_button(), Some(1));
            assert!(d.plan.w < 1920.0, "{}", d.plan.w);
            d.note = None;
            d.refresh();
            d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
        }
        d.theme = theme();
        for n in 0..d.items.len() {
            let i = d.items[n].kind;
            if matches!(i, Kind::App) {
                continue;
            }
            let (rows, _) = d.menu_rows(n);
            if rows.is_empty() {
                continue;
            }
            let mut m = menu::Menu::new(&rows, d.look(), d.dpi).unwrap();
            m.draw(None).unwrap();
            let c = m.canvas();
            std::fs::write(out.join(format!("menu{n:02}-{}x{}.raw", c.w, c.h)), c.pixels()).unwrap();
        }
    }
}

/// The README's pictures: real app icons, made-up content. Needs these apps, and `cover.raw`,
/// a 58x58 BGRA picture for the music, in %DOCK_OUT%.
#[test]
#[ignore]
fn showcase_dock() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(style, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
        let mut d = Dock::new(h).unwrap();
        let out = std::path::PathBuf::from(std::env::var("DOCK_OUT").unwrap());
        let save = |d: &mut Dock, name: &str| {
            let f = out.join(format!("{name}-{}x{}.raw", d.canvas.w, d.canvas.h));
            std::fs::write(f, d.canvas.pixels()).unwrap();
        };
        let day = |name, sky, high| weather::Day { name, sky, high };
        d.weather = Some(Weather {
            city: "Lisbon".into(),
            now: 19,
            sky: Sky::Partly,
            days: vec![day("Sat", Sky::Clear, 21), day("Sun", Sky::Partly, 20), day("Mon", Sky::Rain, 17)],
        });
        let cover = icons::rounded(icons::Tile { size: 58, px: std::fs::read(out.join("cover.raw")).unwrap() });
        d.track = Some(Track {
            title: "Clair de Lune".into(),
            artist: "Claude Debussy".into(),
            app: "x".into(),
            playing: true,
            time: media::Timeline { position: 38, length: 100, updated: 0, rate: 1.0 },
            art: Some(std::sync::Arc::new(cover)),
        });
        d.battery = Some((82, false));
        d.load_art();
        d.intro = None;
        let apps = [
            "Microsoft.Windows.Explorer",
            "Chrome",
            "Microsoft.VisualStudioCode",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "zoom.us.Zoom Video Meetings",
        ];
        d.pins = apps
            .iter()
            .enumerate()
            .filter_map(|(k, id)| {
                let mut a = apps::describe(&format!("shell:AppsFolder\\{id}"))?;
                a.id = apps::Identity { exe: format!("sample{k}"), aumid: String::new() };
                Some(a)
            })
            .collect();
        let settle = |d: &mut Dock| {
            d.refresh();
            d.items.retain(|i| i.kind != Kind::App || i.key.starts_with("sample"));
            for (n, i) in d.items.iter_mut().filter(|i| i.kind == Kind::App).enumerate() {
                i.windows = if n == 0 { vec![] } else { vec![1] };
            }
            let w = d.arrange(&Pointer::NONE).w + d.px(400.0);
            d.canvas.set_width(w as i32).unwrap();
            d.hover = false;
            for _ in 0..60 {
                d.last_frame = Instant::now() - Duration::from_millis(16);
                d.paint();
            }
        };
        let zoom = "zoom.us.Zoom Video Meetings";
        let note = |title: &str, body: &str, app: &str, aumid: &str, buttons: &[&str]| notify::Note {
            title: title.into(),
            body: body.into(),
            app: app.into(),
            aumid: aumid.into(),
            photo: None,
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
        };
        for light in [false, true] {
            let theme = if light { "light" } else { "dark" };
            d.theme = theme_for(light);
            d.note = None;
            settle(&mut d);
            save(&mut d, &format!("dock-{theme}"));
            let message = note("Maya Fernandes", "Landed! See you at seven?", "Zoom", zoom, &[]);
            d.show_note(message, 0.0, layout::NOTE_W);
            settle(&mut d);
            save(&mut d, &format!("message-{theme}"));
            d.note = None;
            let clock = "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App";
            d.show_note(note("Pasta", "Timer done", "Clock", clock, &["Snooze", "Dismiss"]), 0.0, layout::CALL_W);
            settle(&mut d);
            d.born = Instant::now() - Duration::from_millis(1200);
            d.paint();
            save(&mut d, &format!("alarm-{theme}"));
        }
        d.theme = theme_for(false);
        d.note = None;
        let call = note("Maya Fernandes", "Incoming video call", "Zoom", zoom, &["Answer", "Decline"]);
        d.show_note(call, 0.0, layout::CALL_W);
        settle(&mut d);
        for n in 0..90 {
            d.born = Instant::now() - Duration::from_millis(1500 + 50 * n);
            d.paint();
            save(&mut d, &format!("film{n:02}"));
        }
    }
}
