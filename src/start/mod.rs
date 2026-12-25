//! Our own Start menu: search, pinned and recent apps, all apps, and power.
//!
//! It has a thread of its own, which sleeps while the menu is closed. The panel is kept between
//! openings, icons included, so that it opens at once.

mod actions;
pub mod catalog;
mod draw;
mod edit;
mod input;
mod layout;
mod motion;
mod results;
mod search;
#[cfg(test)]
pub mod tests;
mod window;

use crate::system::winkey;
use crate::ui::design::{self as ds, Brush, Look};
use crate::ui::menu::{self, Icon, Row};
use crate::ui::render::{rect, Canvas, Rgba};
use crate::ui::theme;
use actions::*;
use catalog::Entry;
use edit::*;
use layout::*;
use results::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

static UI: AtomicU32 = AtomicU32::new(0); // the menu's thread, 0 while it cannot be used
static OPEN: AtomicBool = AtomicBool::new(false);
static DOCK: AtomicIsize = AtomicIsize::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0); // calls so far, so that none gets lost
static PLACE: Mutex<Option<Place>> = Mutex::new(None);

/// Apps the dock should pin, announced with `WM_PIN`.
pub static TO_PIN: Mutex<Vec<String>> = Mutex::new(vec![]);
pub const WM_PIN: u32 = WM_APP + 6;
const WM_ASK: u32 = WM_APP + 20;
const WM_SHUT: u32 = WM_APP + 21;
const WM_NEWS: u32 = WM_APP + 22;

#[derive(Clone, Copy)]
pub struct Place {
    pub x: i32,
    pub bottom: i32,
    pub monitor: RECT,
    pub scale: f32,
    pub look: Look,
}

pub fn ready() -> bool {
    UI.load(SeqCst) != 0
}

pub fn is_open() -> bool {
    OPEN.load(SeqCst)
}

fn post(m: u32) -> bool {
    let ui = UI.load(SeqCst);
    ui != 0 && unsafe { PostThreadMessageW(ui, m, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// Open the menu, or close it if it is up. False if it cannot be used.
pub fn toggle(p: Place) -> bool {
    *PLACE.lock().unwrap() = Some(p);
    ASKED.fetch_add(1, SeqCst);
    post(WM_ASK)
}

pub fn close() {
    if is_open() {
        ASKED.fetch_add(1, SeqCst);
        post(WM_SHUT);
    }
}

fn icon_px(scale: f32) -> usize {
    (TILE * scale).round() as usize
}

/// `dock` hears about the Windows key and about apps to pin.
pub fn start(dock: isize) {
    DOCK.store(dock, SeqCst);
    let ask = catalog::start(|| {
        post(WM_NEWS);
    });
    let first = ask.clone();
    std::thread::spawn(move || {
        // After the dock's own opening animation.
        std::thread::sleep(Duration::from_millis(2500));
        let _ = first.send(icon_px(crate::system::desktop::metrics().1));
    });
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // makes the message queue
        UI.store(GetCurrentThreadId(), SeqCst);
        let mut asked = None;
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.hwnd.is_invalid() && m.message == WM_ASK {
                let Some(p) = PLACE.lock().unwrap().take() else { continue };
                OPEN.store(true, SeqCst);
                // Made afresh each time: that takes a blink, and kept ready it would hold on to
                // more memory than all the rest of the dock.
                let ran = Panel::new(p, Some(ask.clone())).and_then(|mut panel| {
                    panel.asked = asked;
                    panel.run()?;
                    asked = panel.asked;
                    Ok(())
                });
                OPEN.store(false, SeqCst);
                crate::ui::render::forget();
                if ran.is_err() {
                    // Let Windows have the key back for good, and open its Start this time.
                    UI.store(0, SeqCst);
                    return winkey::windows_start();
                }
            }
            DispatchMessageW(&m);
        }
    });
    winkey::start(dock);
}

enum Ev {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    Right(f32, f32),
    Wheel(i32),
    Key(VIRTUAL_KEY),
    Char(u16),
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
        // Holding Enter must not confirm what it just asked about.
        WM_KEYDOWN if wp.0 == VK_RETURN.0 as usize && lp.0 & (1 << 30) != 0 => return LRESULT(0),
        WM_KEYDOWN => Ev::Key(VIRTUAL_KEY(wp.0 as u16)),
        WM_CHAR => Ev::Char(wp.0 as u16),
        WM_SETTINGCHANGE | WM_THEMECHANGED => Ev::Theme,
        WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED => Ev::Close,
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    };
    EVENTS.with_borrow_mut(|q| q.push(e));
    LRESULT(0)
}

/// The name on the account, or the short one if that is not to be had.
fn user_name() -> String {
    let short = std::env::var("USERNAME").unwrap_or_default();
    let read = |name| unsafe {
        let (mut b, mut n) = ([0u16; 256], 512u32);
        let path = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI");
        RegGetValueW(HKEY_LOCAL_MACHINE, path, name, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n))
            .is_ok()
            .then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
    };
    // That is about whoever signed in last, which might be someone else.
    let is_us = read(w!("LastLoggedOnSAMUser"))
        .is_some_and(|u| u.rsplit('\\').next().is_some_and(|u| u.eq_ignore_ascii_case(&short)));
    read(w!("LastLoggedOnDisplayName")).filter(|n| is_us && !n.trim().is_empty()).unwrap_or(short)
}

const EDGE: f32 = 20.0; // transparent margin that holds the shadow
const OPENING: f32 = 0.20;
const CLOSING: f32 = 0.14;
const TURN: f32 = 0.18; // page changes

/// Shift and opacity for a group of things on the move.
#[derive(Clone, Copy)]
struct Pen {
    x: f32,
    y: f32,
    a: f32,
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Move towards `to`; true while not there yet.
fn glide(v: &mut f32, to: f32, dt: f32, pace: f32, close: f32) -> bool {
    *v += (to - *v) * (1.0 - (-dt / pace).exp());
    if (to - *v).abs() < close {
        *v = to;
    }
    *v != to
}

struct Panel {
    place: Place,
    h: f32,
    canvas: Canvas,
    hwnd: Option<HWND>,
    ask: Option<Sender<usize>>,
    asked: Option<Instant>,
    /// Pins are read from and written to disk.
    saves: bool,
    backdrop: Option<ID2D1Bitmap>,
    backdrop_for: Rgba,
    tile_text: IDWriteTextFormat,
    input_text: IDWriteTextFormat,
    icons: RefCell<HashMap<String, (usize, ID2D1Bitmap)>>,
    user: String,

    apps: Arc<Vec<Entry>>,
    loaded: bool,
    pins: Vec<String>,
    pinned: Vec<usize>,
    recent: Vec<usize>,
    shape: Shape,
    hits: Vec<Hit>,

    page: Page,
    from: Page,
    /// Seconds since the page changed and since the menu opened.
    turned: f32,
    from_scroll: f32,
    age: f32,
    /// 0 closed, 1 open.
    open: f32,
    closing: bool,
    edit: Edit,
    typed_at: Instant,
    caret: bool,
    half: Option<u16>,
    cur: Option<Spot>,
    keyed: bool,
    pressed: Option<Spot>,
    mouse: Option<(f32, f32)>,
    scroll: f32,
    scroll_to: f32,
    glow: (Box4, f32),
    glow_page: Page,
    rows: HashMap<String, (f32, f32)>,
    power: bool,
    power_in: f32,
    armed: Option<(Power, Instant)>,
}

fn height_for(p: &Place) -> f32 {
    TALL.min((p.bottom - p.monitor.top) as f32 / p.scale - 8.0).max(320.0)
}

impl Panel {
    fn new(place: Place, ask: Option<Sender<usize>>) -> Result<Self> {
        let h = height_for(&place);
        let px = |d: f32| ((d + EDGE * 2.0) * place.scale).ceil() as i32;
        let (tile_text, input_text) = unsafe {
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |size: f32, align| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * place.scale,
                    w!(""),
                )?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let tile = format(12.0, DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let sign = dw.CreateEllipsisTrimmingSign(&tile)?;
            tile.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &sign,
            )?;
            (tile, format(15.0, DWRITE_TEXT_ALIGNMENT_LEADING)?)
        };
        let mut p = Panel {
            canvas: Canvas::new(px(W), px(h), place.scale)?,
            h,
            place,
            hwnd: None,
            saves: ask.is_some(),
            ask,
            asked: None,
            backdrop: None,
            backdrop_for: (0.0, 0.0, 0.0, 0.0),
            tile_text,
            input_text,
            icons: RefCell::default(),
            user: user_name(),
            apps: Arc::default(),
            loaded: false,
            pins: vec![],
            pinned: vec![],
            recent: vec![],
            shape: Shape::default(),
            hits: vec![],
            page: Page::Home,
            from: Page::Home,
            turned: 9.0,
            from_scroll: 0.0,
            age: 0.0,
            open: 0.0,
            closing: false,
            edit: Edit::default(),
            typed_at: Instant::now(),
            caret: true,
            half: None,
            cur: None,
            keyed: false,
            pressed: None,
            mouse: None,
            scroll: 0.0,
            scroll_to: 0.0,
            glow: ([0.0; 4], 0.0),
            glow_page: Page::Home,
            rows: HashMap::new(),
            power: false,
            power_in: 0.0,
            armed: None,
        };
        if p.saves {
            p.adopt_latest();
        }
        Ok(p)
    }

    fn adopt_latest(&mut self) {
        let latest = catalog::LATEST.lock().unwrap().clone();
        if let Some(a) = latest {
            let pins = catalog::load_pins().unwrap_or_else(|| {
                let p = catalog::first_pins(&a);
                catalog::save_pins(&p);
                p
            });
            self.adopt(a, pins);
        }
    }

    fn adopt(&mut self, apps: Arc<Vec<Entry>>, pins: Vec<String>) {
        // Results count by position, so those under the pointer must be looked up again.
        (self.apps, self.pins, self.loaded) = (apps, pins, true);
        self.sort_out();
        if !self.edit.text.is_empty() {
            self.look_up();
        }
    }

    /// Everything that follows from the apps and pins.
    fn sort_out(&mut self) {
        self.pinned = self.pins.iter().filter_map(|id| self.apps.iter().position(|a| a.id == *id)).collect();
        self.recent = catalog::recent(&self.apps, &self.pins, catalog::now(), 6);
        let mut groups: Vec<(char, usize)> = vec![];
        for a in self.apps.iter() {
            let l = catalog::letter(&a.name);
            match groups.last_mut() {
                Some(g) if g.0 == l => g.1 += 1,
                _ => groups.push((l, 1)),
            }
        }
        (self.shape.pins, self.shape.recent, self.shape.groups) = (self.pinned.len(), self.recent.len(), groups);
    }

    fn look_up(&mut self) {
        let found = find(&self.edit.string(), &self.apps, catalog::now());
        self.shape.hits = found.iter().map(|f| f.1).collect();
        self.hits = found.into_iter().map(|f| f.0).collect();
    }

    fn app_at(&self, s: Spot) -> Option<&Entry> {
        let n = match s {
            Spot::Pin(n) => *self.pinned.get(n)?,
            Spot::Recent(n) => *self.recent.get(n)?,
            Spot::App(n) => n,
            Spot::Hit(n) => match self.hits.get(n)? {
                Hit::App(a) => *a,
                _ => return None,
            },
            _ => return None,
        };
        self.apps.get(n)
    }

    /// As it is when it opens.
    fn reset(&mut self) {
        self.edit = Edit::default();
        (self.page, self.from, self.turned, self.age) = (Page::Home, Page::Home, 9.0, 0.0);
        (self.open, self.closing, self.cur, self.keyed, self.pressed, self.mouse) =
            (0.0, false, None, false, None, None);
        (self.scroll, self.scroll_to, self.glow.1) = (0.0, 0.0, 0.0);
        (self.power, self.power_in, self.armed, self.half) = (false, 0.0, None, None);
        self.rows.clear();
        self.typed_at = Instant::now();
    }

    fn turn(&mut self, to: Page) {
        if self.page != to {
            (self.from, self.from_scroll, self.page, self.turned) = (self.page, self.scroll, to, 0.0);
            (self.scroll, self.scroll_to, self.cur, self.keyed) = (0.0, 0.0, None, false);
            if to == Page::Search {
                self.rows.clear();
            }
        }
    }

    fn body(&self) -> Body {
        body(self.page, &self.shape)
    }

    fn max_scroll(&self) -> f32 {
        (self.body().height - view(self.page, self.h)[3]).max(0.0)
    }

    fn scroll_by(&mut self, d: f32) {
        self.scroll_to = (self.scroll_to + d).clamp(0.0, self.max_scroll());
    }

    fn fixed(&self) -> Vec<(Spot, Box4)> {
        fixed(self.page, &self.shape, self.h, !self.edit.text.is_empty(), self.power)
    }

    fn hit(&self, x: f32, y: f32) -> Option<Spot> {
        let f = self.fixed();
        if self.power && inside(power_box(self.h), x, y) {
            return f.iter().rev().find(|(z, b)| matches!(z, Spot::Off(_)) && inside(*b, x, y)).map(|z| z.0);
        }
        if let Some(z) = f.iter().rev().find(|(_, b)| inside(*b, x, y)) {
            return Some(z.0);
        }
        let v = view(self.page, self.h);
        if !inside(v, x, y) {
            return None;
        }
        self.body().spots.iter().find(|(_, b)| inside(*b, x, y - v[1] + self.scroll)).map(|z| z.0)
    }

    /// Where a spot is in the panel right now.
    fn box_of(&self, s: Spot) -> Option<Box4> {
        let v = view(self.page, self.h);
        self.fixed().into_iter().find(|z| z.0 == s).map(|z| z.1).or_else(|| {
            self.body().spots.into_iter().find(|z| z.0 == s).map(|(_, b)| [b[0], b[1] + v[1] - self.scroll, b[2], b[3]])
        })
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(h) = self.hwnd {
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}

/// What a row of an app's menu does.
#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Run(Action),
    Pin,
    First,
}
