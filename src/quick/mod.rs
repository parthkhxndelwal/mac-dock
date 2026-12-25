//! Our own Quick Settings, in place of Windows' flyout, and the Win+A key that opens it.
//!
//! The panel has a thread of its own, so the dock keeps running underneath. That thread sleeps
//! until it is called, and the workers behind the controls live only as long as the panel is up.

mod clipboard;
mod draw;
mod input;
mod keys;
mod layout;
#[cfg(test)]
mod tests;
mod window;

use crate::system::bluetooth::{Bt, Kind, Question};
use crate::system::controls::{self, Attempt, Phase, Read, Sound, State, Workers};
use crate::system::tray::{Tray, TrayIcon};
use crate::system::wifi::{self, Auth, Net, Network, Reach, Secret};
use crate::ui::design::{self as ds, Brush, Look};
use crate::ui::intro;
use crate::ui::render::{rect, Canvas, Rgba};
use crate::ui::theme;
use clipboard::*;
use keys::*;
pub use keys::{windows_flyout, WM_WIN_A};
use layout::*;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy)]
pub struct Place {
    pub x: i32,
    pub bottom: i32,
    pub monitor: RECT,
    pub scale: f32,
    pub look: Look,
}

pub fn is_open() -> bool {
    OPEN.load(SeqCst)
}

/// Open the panel, or close it if it is up. False if it cannot be used.
pub fn toggle(p: Place) -> bool {
    let ui = UI.load(SeqCst);
    *PLACE.lock().unwrap() = Some(p);
    ui != 0 && unsafe { PostThreadMessageW(ui, WM_TOGGLE, WPARAM(0), LPARAM(0)) }.is_ok()
}

pub fn close() {
    if is_open() {
        let _ = unsafe { PostThreadMessageW(UI.load(SeqCst), WM_SHUT, WPARAM(0), LPARAM(0)) };
    }
}

/// `dock` is told about Win+A with `WM_WIN_A`.
pub fn start(dock: isize) {
    DOCK.store(dock, SeqCst);
    std::thread::spawn(|| unsafe {
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // makes the message queue
        UI.store(GetCurrentThreadId(), SeqCst);
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.hwnd.is_invalid() && m.message == WM_TOGGLE {
                let Some(p) = PLACE.lock().unwrap().take() else { continue };
                OPEN.store(true, SeqCst);
                let ran = Panel::new(p).and_then(|mut panel| panel.run());
                OPEN.store(false, SeqCst);
                crate::ui::render::forget();
                if ran.is_err() {
                    // Let Windows have the key back for good, and open its flyout this time.
                    UI.store(0, SeqCst);
                    return windows_flyout();
                }
            }
            DispatchMessageW(&m);
        }
    });
    // Keys wait for this thread's answer, so it does nothing else.
    std::thread::spawn(|| unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(inst.into()), 0).is_err() {
            return; // Win+A then simply stays with Windows
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

enum Ev {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    Right(f32, f32),
    Wheel(i32),
    Key(VIRTUAL_KEY),
    Char(char),
    Changed,
    Theme,
    Close,
}

thread_local!(static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(vec![]) });

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    let e = match m {
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut t) };
            Ev::Move(x, y)
        }
        WM_MOUSELEAVE => Ev::Leave,
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(h) };
            Ev::Down(x, y)
        }
        WM_LBUTTONUP => {
            let _ = unsafe { ReleaseCapture() };
            Ev::Up(x, y)
        }
        WM_RBUTTONUP => Ev::Right(x, y),
        WM_MOUSEWHEEL => Ev::Wheel((wp.0 >> 16) as u16 as i16 as i32),
        WM_KEYDOWN => Ev::Key(VIRTUAL_KEY(wp.0 as u16)),
        WM_CHAR => Ev::Char(char::from_u32(wp.0 as u32).unwrap_or('\0')),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_CHANGED => Ev::Changed,
        WM_SETTINGCHANGE | WM_THEMECHANGED => Ev::Theme,
        WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED => Ev::Close,
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    };
    EVENTS.with_borrow_mut(|q| q.push(e));
    LRESULT(0)
}

const TRAY_ICON: f32 = 20.0;
const EDGE: f32 = 18.0; // transparent margin that holds the shadow
/// How long Windows may take to switch a radio before the panel shows what it really is.
const PATIENCE: Duration = Duration::from_secs(6);

pub struct Panel {
    place: Place,
    canvas: Canvas,
    state: State,
    page: Page,
    /// The list last shown, which is still seen while it slides away.
    list: Page,
    ui: Ui,
    typed: String,
    reveal: bool,
    /// Numbers the attempts, so late answers to old ones are not mixed up with new ones.
    serial: u32,
    connecting: bool,
    /// Stay up until then, so the outcome can be read.
    hold: Option<Instant>,
    window: HWND,
    before: HWND,
    heights: Vec<(String, f32)>,
    spark: Option<Spark>,
    /// The pictures of the tray icons, by row.
    art: Vec<(String, ID2D1Bitmap)>,
    clock: Instant,
    scroll: f32,
    hot: Option<Zone>,
    focus: Option<Zone>,
    pressed: Option<Zone>,
    wheel: i32,
    /// Sliders the user just moved: older readings must not pull them back.
    held: [Option<Instant>; 2],
    /// Wi-Fi and Bluetooth as just switched by the user, until Windows agrees.
    wanted: [Option<(bool, Instant)>; 2],

    // What is on its way on screen. `step` moves these.
    turn: f32,
    scroll_to: f32,
    glow: Vec<(Zone, f32)>,
    lamps: [f32; 2],
    /// 0 gone, 1 fully open.
    shown: f32,
    corner: (i32, i32),
    // Where and how strongly the page being drawn appears.
    shift: Cell<(f32, f32)>,
    fade: Cell<f32>,
}

/// The dock's own opening animation, played by something that just connected.
struct Spark {
    /// The row, or on the main page the tile.
    key: String,
    tile: usize,
    /// Set once its row has stopped moving.
    started: Option<Instant>,
    light: Option<(intro::Layers, usize, Vec<u8>)>,
}

fn signal_glyph(n: &Network) -> char {
    match n.signal {
        0..=25 => '\u{E872}',
        26..=50 => '\u{E873}',
        51..=75 => '\u{E874}',
        _ => '\u{E701}',
    }
}

impl Panel {
    pub fn new(place: Place) -> Result<Self> {
        let px = |d: f32| ((d + EDGE * 2.0) * place.scale).ceil() as i32;
        Ok(Panel {
            canvas: Canvas::new(px(W), px(H), place.scale)?,
            place,
            state: State::default(),
            page: Page::Main,
            list: Page::Networks,
            ui: Ui::default(),
            typed: String::new(),
            reveal: false,
            serial: 0,
            connecting: false,
            hold: None,
            window: HWND::default(),
            before: HWND::default(),
            heights: vec![],
            spark: None,
            art: vec![],
            clock: Instant::now(),
            scroll: 0.0,
            hot: None,
            focus: None,
            pressed: None,
            wheel: 0,
            held: [None; 2],
            wanted: [None; 2],
            turn: 0.0,
            scroll_to: 0.0,
            glow: vec![],
            lamps: [0.0; 2],
            shown: 1.0,
            corner: (0, 0),
            shift: Cell::new((0.0, 0.0)),
            fade: Cell::new(1.0),
        })
    }

    fn zones(&self) -> Vec<(Zone, Box4)> {
        zones(self.page, &self.state, &self.placed(self.page), self.scroll)
    }

    fn rows(&self) -> Vec<Row> {
        rows(self.page, &self.state, &self.ui)
    }

    fn placed(&self, page: Page) -> Vec<Placed> {
        let mut y = 0.0;
        rows(page, &self.state, &self.ui)
            .into_iter()
            .map(|r| {
                let open = self.heights.iter().find(|h| h.0 == r.key).map_or(0.0, |h| h.1);
                let at = y;
                y += ROW + open;
                (r, at, open)
            })
            .collect()
    }

    /// How far each row should be open.
    fn wanted_height(&self, r: &Row) -> f32 {
        if self.ui.open.as_ref() == Some(&r.key) {
            r.below()
        } else {
            0.0
        }
    }

    fn max_scroll(&self) -> f32 {
        let all: f32 = self.rows().iter().map(|r| ROW + self.wanted_height(r)).sum();
        (all - LIST_H).max(0.0)
    }

    /// Scroll as little as needed to have all of a row in view, opened.
    fn reveal_row(&mut self, key: &str) {
        let mut y = 0.0;
        for r in self.rows() {
            let h = ROW + self.wanted_height(&r);
            if r.key == key {
                self.scroll_to =
                    self.scroll_to.clamp((y + h - LIST_H).max(0.0).min(y), y.max(0.0)).min(self.max_scroll());
                return;
            }
            y += h;
        }
    }

    /// Take the keyboard, for typing in the panel, or hand it back to the app that had it.
    fn keyboard(&self, take: bool) {
        TYPING.store(take, SeqCst);
        if self.window.is_invalid() {
            return;
        }
        unsafe {
            if take {
                // Windows gives focus only to whoever had the last input. An empty mouse event of
                // our own makes that us.
                let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
                SendInput(&[nothing], size_of::<INPUT>() as i32);
                let _ = SetForegroundWindow(self.window);
            } else if GetForegroundWindow() == self.window {
                let _ = SetForegroundWindow(self.before);
            }
        }
    }

    fn open_row(&mut self, key: &str, asking: bool) {
        if self.ui.open.as_deref() != Some(key) || self.ui.asking != asking {
            self.forget_typed();
        }
        (self.ui.open, self.ui.asking, self.ui.confirm, self.focus) = (Some(key.into()), asking, None, None);
        self.keyboard(asking);
        self.reveal_row(key);
    }

    fn close_row(&mut self) {
        self.forget_typed();
        let had = self.ui.asking;
        (self.ui.open, self.ui.asking, self.ui.confirm, self.focus) = (None, false, None, None);
        if had {
            self.keyboard(false);
        }
    }

    fn forget_typed(&mut self) {
        // Written over, not just let go.
        unsafe { self.typed.as_bytes_mut() }.fill(0);
        self.typed.clear();
        self.reveal = false;
    }

    fn is_busy(&self) -> bool {
        [&self.state.wifi_try, &self.state.bt_try].iter().any(|t| t.as_ref().is_some_and(|t| t.phase == Phase::Busy))
    }

    /// React to how an attempt ended.
    fn outcome(&mut self, a: Attempt, page: Page) {
        let secs = |s| Some(Instant::now() + Duration::from_secs(s));
        match a.phase {
            Phase::Busy => {}
            Phase::Done => {
                if self.ui.open.as_ref() == Some(&a.key) {
                    self.close_row();
                }
                if page == Page::Networks || self.connecting {
                    self.reveal_row(&a.key);
                    self.spark =
                        Some(Spark { key: a.key, tile: (page == Page::Devices) as usize, started: None, light: None });
                    self.hold = secs(2);
                }
            }
            Phase::Asks(_) => {
                let typed = std::mem::take(&mut self.typed); // to correct it, not start over
                if self.page != page {
                    self.show_page(page);
                }
                self.open_row(&a.key, true);
                self.typed = typed;
                self.hold = secs(10);
            }
            Phase::Failed(_) => {
                if self.ui.open.as_ref() == Some(&a.key) {
                    self.close_row();
                }
                self.reveal_row(&a.key);
                self.hold = secs(6);
            }
        }
    }

    /// Window pixels to panel dips.
    fn dips(&self, x: f32, y: f32) -> (f32, f32) {
        (x / self.place.scale - EDGE, y / self.place.scale - EDGE - (H - height(self.turn)))
    }

    fn holds(&self, slider: usize) -> bool {
        self.held[slider].is_some_and(|t| t.elapsed() < Duration::from_millis(1100))
            || self.pressed == Some([Zone::Brightness, Zone::Volume][slider])
    }

    fn adopt(&mut self, mut new: State) {
        if self.holds(0) {
            new.brightness = self.state.brightness.clone();
        }
        if self.holds(1) {
            new.volume = self.state.volume.clone();
        }
        for (wanted, real) in self.wanted.iter_mut().zip([&mut new.wifi, &mut new.bluetooth]) {
            if let Some((on, since)) = *wanted {
                if *real == Read::Got(on) || since.elapsed() > PATIENCE {
                    *wanted = None;
                } else {
                    *real = Read::Got(on);
                }
            }
        }
        let fresh = |a: &Option<Attempt>| a.as_ref().is_none_or(|a| a.serial >= self.serial);
        for (new, old) in [(&mut new.wifi_try, &self.state.wifi_try), (&mut new.bt_try, &self.state.bt_try)] {
            // Just started here: the workers have yet to hear of it.
            if !fresh(new)
                || new.is_none() && old.as_ref().is_some_and(|o| o.phase == Phase::Busy && o.serial == self.serial)
            {
                new.clone_from(old);
            }
        }
        let old = std::mem::replace(&mut self.state, new);
        if old.tray != self.state.tray {
            let art = |t: &TrayIcon| {
                let p = t.picture.as_ref()?;
                Some((t.id.clone(), self.canvas.picture(&p.px, p.size as i32, p.size as i32)?))
            };
            self.art = self.state.tray.got().into_iter().flat_map(|l| l.iter()).filter_map(art).collect();
        }
        let ended = |old: &Option<Attempt>, new: &Option<Attempt>| {
            new.clone().filter(|n| old.as_ref() != Some(n) && n.phase != Phase::Busy)
        };
        if let Some(a) = ended(&old.wifi_try, &self.state.wifi_try) {
            self.outcome(a, Page::Networks);
        }
        if let Some(a) = ended(&old.bt_try, &self.state.bt_try) {
            self.outcome(a, Page::Devices);
        }
        if old.question != self.state.question {
            match (&self.state.question, &self.state.bt_try) {
                (Some(q), Some(t)) => {
                    let (code, key) = (*q == Question::Code, t.key.clone());
                    if self.page != Page::Devices {
                        self.show_page(Page::Devices);
                    }
                    self.open_row(&key, code);
                }
                _ => self.close_row(),
            }
        }
        // The open row may be gone, or have nothing left to open.
        if self.page != Page::Main
            && self.ui.open.is_some()
            && !self.rows().iter().any(|r| self.ui.open.as_ref() == Some(&r.key) && r.below() > 0.0)
        {
            self.close_row();
        }
        self.scroll_to = self.scroll_to.min(self.max_scroll());
    }

    /// Switch a radio: 0 Wi-Fi, 1 Bluetooth. Shown at once, though Windows takes a moment.
    fn flip(&mut self, n: usize, work: &Workers) {
        let r = if n == 0 { &mut self.state.wifi } else { &mut self.state.bluetooth };
        if let Read::Got(on) = r {
            *on = !*on;
            self.wanted[n] = Some((*on, Instant::now()));
            let _ = if n == 0 { work.net.send(Net::Wifi(*on)).is_ok() } else { work.bt.send(Bt::Power(*on)).is_ok() };
        }
    }

    fn lamp_targets(&self) -> [f32; 2] {
        [&self.state.wifi, &self.state.bluetooth].map(|r| (*r == Read::Got(true)) as u8 as f32)
    }

    /// Move everything that is on its way. False once all of it has arrived.
    fn step(&mut self, dt: f32) -> bool {
        let before = (self.turn, self.scroll, self.lamps, self.glow.clone(), self.heights.clone());
        for r in self.rows() {
            let to = self.wanted_height(&r);
            match self.heights.iter_mut().find(|h| h.0 == r.key) {
                Some(h) => h.1 = toward(h.1, to, dt * (90.0 + 9.0 * (to - h.1).abs())),
                None if to > 0.0 => self.heights.push((r.key, 0.0)),
                None => {}
            }
        }
        let open = self.ui.open.clone();
        self.heights.retain(|h| h.1 > 0.0 || open.as_ref() == Some(&h.0));
        self.turn = toward(self.turn, (self.page != Page::Main) as u8 as f32, dt / 0.24);
        for (v, to) in self.lamps.iter_mut().zip([&self.state.wifi, &self.state.bluetooth]) {
            *v = toward(*v, (*to == Read::Got(true)) as u8 as f32, dt / 0.18);
        }
        let gap = self.scroll_to - self.scroll;
        self.scroll = if gap.abs() < 0.4 { self.scroll_to } else { self.scroll + gap * (1.0 - (-dt * 20.0).exp()) };
        let hot = self.hot.filter(|z| self.pressed.is_none() || self.pressed == Some(*z));
        if let Some(z) = hot.filter(|z| !self.glow.iter().any(|g| g.0 == *z)) {
            self.glow.push((z, 0.0));
        }
        for (z, v) in &mut self.glow {
            *v = toward(*v, (hot == Some(*z)) as u8 as f32, dt / if hot == Some(*z) { 0.07 } else { 0.14 });
        }
        self.glow.retain(|(z, v)| *v > 0.0 || hot == Some(*z));
        before != (self.turn, self.scroll, self.lamps, self.glow.clone(), self.heights.clone())
    }
}
