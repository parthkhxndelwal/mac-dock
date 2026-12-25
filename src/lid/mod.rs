//! Unfolds the desktop from the hinge when the laptop's lid is lifted.
//!
//! The lid only reports open or shut, so the animation runs on time. Shutting the lid puts up a
//! black cover; lifting it replaces the cover with the animation, so the plain desktop never
//! flashes up first. The cover is excluded from capture, which lets it photograph what is under it.
//!
//! The graphics take some 60 MB, so they are only there from the lid shutting until the end of the
//! animation. Meanwhile this is one hidden window and a thread that sleeps.

mod gpu;

use crate::settings;
use gpu::{Gpu, Screen};
use std::cell::RefCell;
use std::io::Write;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows::Win32::System::SystemServices::{GUID_CONSOLE_DISPLAY_STATE, GUID_LIDSWITCH_STATE_CHANGE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ev {
    Lid(bool),
    Display(bool),
    Quit,
}

thread_local!(static EVENTS: RefCell<Vec<(Instant, Ev)>> = const { RefCell::new(vec![]) });

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |e| EVENTS.with_borrow_mut(|q| q.push((Instant::now(), e)));
    match m {
        WM_POWERBROADCAST if wp.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let s = unsafe { &*(lp.0 as *const POWERBROADCAST_SETTING) };
            if s.PowerSetting == GUID_LIDSWITCH_STATE_CHANGE {
                push(Ev::Lid(s.Data[0] != 0));
            } else if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                push(Ev::Display(s.Data[0] != 0));
            }
            LRESULT(1)
        }
        WM_CLOSE | WM_ENDSESSION => {
            push(Ev::Quit);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}

/// Times only, to tune the animation to this laptop's switch.
fn log(text: &str) {
    let path = settings::folder().join("lid-log.txt");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 200_000) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = unsafe { GetLocalTime() };
        let _ = writeln!(f, "{:02}:{:02}:{:02}.{:03} {text}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    }
}

/// Quick off the mark, long gentle finish.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - (1.0 - t).powf(2.4);
    u * (0.35 + 0.65 * t.powf(0.35))
}

fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

fn photograph(w: i32, h: i32) -> Option<Vec<u8>> {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(dib) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, dib.into());
            // Fails while the PC is locked: then there is nothing of ours to animate.
            if BitBlt(dc, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY).is_ok() {
                let _ = GdiFlush();
                out = Some(std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec());
            }
            SelectObject(dc, old);
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

/// Direct3D's parts may move between threads; only one at a time may use them.
struct Moved(Gpu);
unsafe impl Send for Moved {}

/// What is needed to draw, once the lid has shut.
struct Stage {
    gpu: Gpu,
    screen: Screen,
    pictured: bool,
}

/// A full-screen black window over everything, and what is drawn on it.
struct Cover {
    hwnd: HWND,
    size: (i32, i32),
    stage: Option<Stage>,
}

impl Cover {
    fn new() -> Result<Self> {
        Self::sized(screen_size(), true)
    }

    fn sized(size: (i32, i32), private: bool) -> Result<Self> {
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None)?.into();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("LidOpenCover"),
                w!(""),
                WS_POPUP,
                0,
                0,
                size.0,
                size.1,
                None,
                None,
                Some(inst),
                None,
            )?;
            let c = Cover { hwnd, size, stage: None };
            if private {
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            }
            Ok(c)
        }
    }

    fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if self.stage.is_none() {
                let _ = RedrawWindow(
                    Some(self.hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW | RDW_ERASENOW,
                );
            }
        }
    }

    fn set(&mut self, gpu: Gpu) -> Result<()> {
        let screen = gpu.screen(self.hwnd)?;
        self.stage = Some(Stage { gpu, screen, pictured: false });
        Ok(())
    }

    /// Cover the screen. This races the panel losing power, so the black goes out first, and the
    /// slow start of the graphics runs beside it.
    fn blacken(&mut self) -> Result<()> {
        let began = Instant::now();
        let (w, h) = self.size;
        let gpu = std::thread::spawn(move || Gpu::new(w as u32, h as u32).map(Moved));
        self.raise();
        let black = began.elapsed().as_millis();
        let px = photograph(w, h);
        let shot = began.elapsed().as_millis();
        self.set(gpu.join().map_err(|_| E_FAIL)??.0)?;
        if let (Some(s), Some(px)) = (&mut self.stage, px) {
            let p = s.gpu.loader().load(&px)?;
            s.gpu.set_image(p);
            s.pictured = true;
        }
        log(&format!("black in {black} ms, photographed by {shot} ms, ready by {} ms", began.elapsed().as_millis()));
        Ok(())
    }

    fn hide(&self) {
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        // Hiding takes effect with the next picture Windows composes. Until then nothing may
        // change, or it would be seen as a blink right after the animation.
        for _ in 0..3 {
            let _ = unsafe { DwmFlush() };
        }
    }

    /// Typing cuts the animation short: the desktop is wanted now. The touchpad does not, because
    /// lifting the lid brushes it.
    fn play(&mut self, length: Duration, lifted: Instant) -> Result<u32> {
        // Photographing the desktop takes a moment, so start from the picture taken as the lid
        // shut and swap in the current one while everything is still a blur.
        let (w, h) = self.size;
        let (send, fresh) = std::sync::mpsc::channel();
        if self.stage.is_none() {
            self.set(Gpu::new(w as u32, h as u32)?)?;
        }
        let hwnd = self.hwnd;
        let stage = self.stage.as_mut().ok_or(E_FAIL)?;
        let loader = stage.gpu.loader();
        std::thread::spawn(move || send.send(photograph(w, h).and_then(|px| loader.load(&px).ok())));
        if !stage.pictured {
            let Ok(Some(p)) = fresh.recv() else { return Ok(0) };
            stage.gpu.set_image(p);
        }
        stage.gpu.show(&stage.screen, ease(0.0))?;
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        let _ = typing(); // forget keys from before
        let first = lifted.elapsed();
        let (length, beat) = (length.as_secs_f32(), refresh_interval());
        let start = Instant::now();
        let (mut frames, mut late, mut time) = (0, 0, 0.0f32);
        let mut swapped = 0.0;
        let mut waiting = stage.pictured;
        loop {
            if waiting {
                match fresh.try_recv() {
                    Ok(Some(p)) => {
                        stage.gpu.set_image(p);
                        waiting = false;
                        swapped = time;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    // Locked: what is under the cover is not ours to show.
                    _ => return Ok(frames),
                }
            }
            let t = time / length;
            if (t >= 1.0 && (!waiting || t > 2.0)) || (typing() && t > 0.15) {
                break;
            }
            stage.gpu.show(&stage.screen, ease(t))?;
            frames += 1;
            pump();
            // Step by whole screen refreshes: measured time wobbles, and the eye sees that as
            // judder. Only catch up when a refresh was really missed.
            time += beat;
            let real = start.elapsed().as_secs_f32();
            if real > time + beat * 1.5 {
                time = real;
                late += 1;
            }
        }
        stage.gpu.show(&stage.screen, 1.0)?; // exactly the photograph, so removing the cover is seamless
        log(&format!(
            "first light {} ms, current picture {:.0} ms, {frames} frames at {:.0} Hz, {late} late",
            first.as_millis(),
            swapped * 1000.0,
            1.0 / beat
        ));
        Ok(frames)
    }
}

/// Seconds between screen refreshes. It drops on battery, so ask each time.
fn refresh_interval() -> f32 {
    let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let r = unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t) }.map(|_| t.rateRefresh);
    match r {
        Ok(r) if r.uiNumerator > 0 => (r.uiDenominator as f32 / r.uiNumerator as f32).clamp(1.0 / 500.0, 1.0 / 24.0),
        _ => 1.0 / 60.0,
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Has a keyboard key gone down since the last call? Codes below 8 are mouse buttons.
fn typing() -> bool {
    (8..255).fold(false, |any, k| (unsafe { GetAsyncKeyState(k) } != 0) | any)
}

fn last_input() -> u32 {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut i) };
    i.dwTime
}

fn pump() {
    let mut m = MSG::default();
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// With another screen attached Windows reshuffles the desktop as the lid moves, so stay out of it.
fn single_screen() -> bool {
    unsafe { GetSystemMetrics(SM_CMONITORS) == 1 }
}

fn watch(hwnd: HWND, length: Duration) -> Result<()> {
    unsafe {
        RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_LIDSWITCH_STATE_CHANGE, DEVICE_NOTIFY_WINDOW_HANDLE)?;
        RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE)?;
    }
    let mut lid: Option<bool> = None;
    let mut display = true;
    let mut cover = build();
    let mut up = false;
    let mut shut_at = 0u32;
    let mut used_from: Option<u32> = None; // first input seen with the lid shut
    let mut lifted = Instant::now();
    let mut play_by: Option<Instant> = None; // lid lifted, waiting for the panel to light up
    loop {
        let wait = if play_by.is_some() {
            10
        } else if up {
            500
        } else {
            INFINITE
        };
        unsafe { MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        pump();
        for (at, e) in EVENTS.take() {
            match e {
                Ev::Quit => return Ok(()),
                Ev::Display(on) => {
                    log(if on { "display on" } else { "display off" });
                    display = on;
                }
                Ev::Lid(open) => {
                    let was = lid.replace(open);
                    if open && was == Some(false) {
                        lifted = at;
                        play_by = Some(Instant::now() + Duration::from_secs(3));
                    } else if !open {
                        play_by = None;
                        if was == Some(true) && single_screen() {
                            shut_at = unsafe { GetTickCount() };
                            used_from = None;
                            if cover.as_ref().is_none_or(|c| c.size != screen_size()) {
                                cover = build();
                            }
                            // A lost graphics device shows up here: make a new cover, once.
                            for _ in 0..2 {
                                let Some(c) = &mut cover else { break };
                                match c.blacken() {
                                    Ok(()) => {
                                        up = true;
                                        break;
                                    }
                                    Err(e) => {
                                        log(&format!("cover failed: {e}"));
                                        cover = build();
                                    }
                                }
                            }
                        }
                    }
                    log(if open { "lid open" } else { "lid shut" });
                }
            }
        }
        if let Some(by) = play_by {
            if display || Instant::now() > by {
                play_by = None;
                if single_screen() && !(up && cover.as_ref().is_some_and(|c| c.size == screen_size())) {
                    cover = build(); // the screen changed while the lid was shut
                }
                if let Some(c) = cover.as_mut().filter(|_| single_screen()) {
                    if let Some(s) = &mut c.stage {
                        s.pictured &= up;
                    }
                    match c.play(length, lifted) {
                        Ok(n) => log(&format!("played {n} frames in {} ms", lifted.elapsed().as_millis())),
                        Err(e) => {
                            log(&format!("could not play: {e}"));
                        }
                    }
                }
                cover = renew(cover);
                up = false;
            }
        }
        if up && play_by.is_none() {
            // Someone is using the PC although the lid never reported opening: never hide it from
            // them. One touch is not enough, since closing and lifting the lid cause those.
            let input = last_input();
            if (input.wrapping_sub(shut_at) as i32) > 1500 {
                let first = *used_from.get_or_insert(input);
                if input.wrapping_sub(first) > 3000 {
                    log("in use while shut, cover removed");
                    cover = renew(cover);
                    up = false;
                }
            }
        }
    }
}

fn build() -> Option<Cover> {
    Cover::new().map_err(|e| log(&format!("no cover: {e}"))).ok()
}

/// Take the cover down and put a plain black one in its place, without any graphics.
fn renew(old: Option<Cover>) -> Option<Cover> {
    if let Some(c) = &old {
        c.hide();
    }
    drop(old);
    build()
}

const INFINITE: u32 = u32::MAX;

fn classes() -> Result<HINSTANCE> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        for name in [w!("LidOpenWnd"), w!("LidOpenCover")] {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst,
                lpszClassName: name,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            });
        }
        Ok(inst)
    }
}

/// Watch the lid on a thread of its own. The animation takes `ms`; 0 is none.
pub fn start(ms: f32) {
    if ms <= 0.0 {
        return;
    }
    let length = Duration::from_millis(ms.max(300.0) as u64);
    std::thread::spawn(move || {
        let run = || unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LidOpenWnd"),
                w!("Lid opening"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(classes()?),
                None,
            )?;
            watch(hwnd, length)
        };
        if let Err(e) = run() {
            log(&format!("cannot watch the lid: {e}"));
        }
    });
}

/// Play it once, now.
pub fn preview(ms: f32) -> Result<()> {
    classes()?;
    let mut c = Cover::new()?;
    c.blacken()?;
    std::thread::sleep(Duration::from_millis(250));
    c.play(Duration::from_millis(ms.max(300.0) as u64), Instant::now())?;
    c.hide();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders frames from raw BGRX, showing nothing. LID_IN is a 1920x1080 picture, LID_OUT a folder:
    /// cargo test lid::tests::frames -- --ignored --nocapture
    #[test]
    #[ignore]
    fn frames() {
        let (w, h, out) = (1920, 1080, std::env::var("LID_OUT").unwrap());
        let t = Instant::now();
        let mut g = Gpu::new(w, h).unwrap();
        println!("graphics ready in {:?}", t.elapsed());
        let src = std::fs::read(std::env::var("LID_IN").unwrap()).unwrap();
        let p = g.loader().load(&src).unwrap();
        g.set_image(p);
        println!(
            "GPU ms per frame: {:.2?}, display {:.0} Hz",
            g.cost(&[0.3, 0.3, 0.6, 1.0]).unwrap(),
            1.0 / refresh_interval()
        );
        for n in 0..=20 {
            let px = g.render(ease(n as f32 / 20.0)).unwrap();
            if n == 20 {
                assert!(
                    px.chunks(4).zip(src.chunks(4)).all(|(a, b)| a[..3] == b[..3]),
                    "the last frame is the desktop itself"
                );
            }
            std::fs::write(format!("{out}/lid{n:02}.raw"), px).unwrap();
        }
    }

    /// Takes a cover through several rounds in the corner of the screen, 16 pixels wide. Black must
    /// be there at once, and never show after the picture: cargo test lid::tests::rounds -- --ignored --nocapture
    #[test]
    #[ignore]
    fn rounds() {
        classes().unwrap();
        let pixel = || unsafe {
            let dc = GetDC(None);
            let c = GetPixel(dc, 8, 8).0;
            ReleaseDC(None, dc);
            c
        };
        let (mut late, mut blinks) = (0, 0);
        for _ in 0..15 {
            let mut c = Cover::sized((16, 16), false).unwrap();
            c.raise();
            for _ in 0..2 {
                let _ = unsafe { DwmFlush() };
            }
            late += (pixel() != 0) as u32;
            c.set(Gpu::new(16, 16).unwrap()).unwrap();
            let s = c.stage.as_mut().unwrap();
            let green = s.gpu.loader().load(&[60u8, 160, 60, 255].repeat(256)).unwrap();
            s.gpu.set_image(green);
            for _ in 0..4 {
                s.gpu.show(&s.screen, 1.0).unwrap();
            }
            std::thread::sleep(Duration::from_millis(40));
            assert_eq!(pixel(), 0x003ca03c, "the picture");
            c.hide();
            drop(c);
            let from = Instant::now();
            let mut seen = false;
            while from.elapsed() < Duration::from_millis(60) {
                seen |= pixel() == 0;
            }
            blinks += seen as u32;
        }
        println!("not black at once: {late} of 15; black seen afterwards: {blinks} of 15");
        assert_eq!((late, blinks), (0, 0));
    }

    #[test]
    fn ease_runs_forward_from_shut_to_open() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        for n in 0..100 {
            assert!(ease((n + 1) as f32 / 100.0) >= ease(n as f32 / 100.0), "went backwards at {n}");
        }
    }
}
