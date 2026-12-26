//! The dock itself: what is in it, and the loop that keeps it going.

mod actions;
mod draw;
pub mod layout;
mod notes;
mod still;
#[cfg(test)]
mod tests;

use crate::quick;
use crate::start;
use crate::system::desktop::*;
use crate::system::weather::{self, Sky, Weather};
use crate::system::{apps, jump, media, notify, taskbar, toast, winkey};
use crate::ui::theme::*;
use crate::ui::{design, icons, intro, menu, render};
use crate::{guard, lid, settings};
use apps::{App, Windows};
use layout::{Part, Plan, Pointer, CARD_H, EDGE, ICON, PANEL_H};
use media::{Command, Track};
use menu::{Icon, Row};
use render::{rect, Canvas, Rgba};
use std::cell::{Cell as StdCell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::core::{s, w};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_REFRESH: u32 = WM_APP + 2;
const WM_WIDGETS: u32 = WM_APP + 3;
const BIN: &str = "shell:RecycleBinFolder";
const MARGIN: f32 = 5.0; // between panel and screen edge
const CORNER: f32 = design::SHELL_R;
/// How long a notification stays, and how long when others are waiting.
const NOTE_STAYS: Duration = Duration::from_secs(6);
const LIGHT_EVERY: Duration = Duration::from_millis(33);
/// How long a shake lasts, in seconds, and how often it is drawn.
const SHAKES: f32 = 0.8;
const SHAKE_EVERY: Duration = Duration::from_millis(16);
const NOTE_HURRIES: Duration = Duration::from_secs(3);
const BOUNCE: f32 = 0.62; // seconds per hop

enum Ev {
    Move((f32, f32)),
    Leave,
    Click((f32, f32)),
    Middle((f32, f32)),
    Right((f32, f32)),
    Refresh,
    Widgets,
    QuickSettings,
    WinA,
    WinTap,
    PinWanted,
    /// Windows has begun to slide between desktops, in this window.
    Sliding(isize),
    Theme,
    Rebuild,
    Quit,
}

thread_local! {
    // The window procedure only records events; the main loop acts on them. That way nested
    // message loops (menus, shell calls) can never re-enter the dock's state.
    static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(vec![]) };
    static TRACKING: StdCell<bool> = const { StdCell::new(false) };
    static REFRESH_POSTED: StdCell<bool> = const { StdCell::new(false) };
    static MAIN: StdCell<isize> = const { StdCell::new(0) };
    static TASKBAR_CREATED: StdCell<u32> = const { StdCell::new(0) };
}

fn push(e: Ev) {
    EVENTS.with_borrow_mut(|q| q.push(e));
}

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match m {
        WM_MOUSEMOVE => {
            if !TRACKING.get() {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                TRACKING.set(unsafe { TrackMouseEvent(&mut t) }.is_ok());
            }
            push(Ev::Move(x));
        }
        WM_MOUSELEAVE => {
            TRACKING.set(false);
            push(Ev::Leave);
        }
        WM_LBUTTONUP => push(Ev::Click(x)),
        WM_MBUTTONUP => push(Ev::Middle(x)),
        WM_RBUTTONUP => push(Ev::Right(x)),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_REFRESH => {
            REFRESH_POSTED.set(false);
            push(Ev::Refresh);
        }
        WM_WIDGETS => push(Ev::Widgets),
        quick::WM_WIN_A => push(Ev::WinA),
        winkey::WM_WIN_TAP => push(Ev::WinTap),
        start::WM_PIN => push(Ev::PinWanted),
        WM_DISPLAYCHANGE | WM_DPICHANGED => push(Ev::Rebuild),
        WM_SETTINGCHANGE | WM_THEMECHANGED => push(Ev::Theme),
        WM_CLOSE | WM_ENDSESSION => push(Ev::Quit),
        _ if m != 0 && m == TASKBAR_CREATED.get() => {
            taskbar::explorer_back();
            push(Ev::Rebuild);
        }
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    }
    LRESULT(0)
}

unsafe extern "system" fn on_win_event(_: HWINEVENTHOOK, event: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    // However Quick Settings was opened, it belongs above its button.
    if matches!(event, EVENT_OBJECT_SHOW | EVENT_SYSTEM_FOREGROUND)
        && obj == OBJID_WINDOW.0
        && apps::class_name(h) == "ControlCenterWindow"
    {
        push(Ev::QuickSettings);
    }
    if event == EVENT_OBJECT_SHOW && obj == OBJID_WINDOW.0 && still::is_switcher(&apps::class_name(h)) {
        push(Ev::Sliding(h.0 as isize));
    }
    // Child windows fire constantly and never matter here.
    let top_level = || GetAncestor(h, GA_PARENT) == GetDesktopWindow() || !IsWindow(Some(h)).as_bool();
    if obj == OBJID_WINDOW.0 && child == 0 && h.0 as isize != MAIN.get() && top_level() && !REFRESH_POSTED.replace(true)
    {
        let _ = PostMessageW(Some(HWND(MAIN.get() as *mut _)), WM_REFRESH, WPARAM(0), LPARAM(0));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Start,
    App,
    Bin,
    Status,
    Clock,
    Weather,
    Battery,
    Music,
    Note,
}

/// What a menu row does.
enum Do {
    Nothing,
    Launch(jump::Launch),
    Open(String),
    Activate(isize),
    New,
    Pin,
    Close,
    EndTask,
    EmptyBin,
    Taskbar,
    Settings,
    Quit,
}

struct Item {
    kind: Kind,
    app: Option<App>,
    key: String,
    name: String,
    pinned: bool,
    windows: Vec<isize>,
    bounce: Option<Instant>,
    /// Hover growth in the grid, 0..=1.
    zoom: f32,
}

impl Item {
    fn is_icon(&self) -> bool {
        matches!(self.kind, Kind::Start | Kind::App | Kind::Bin | Kind::Status)
    }
}

/// The startup animation. The clock starts with the first frame that is actually shown.
#[derive(Default)]
struct Intro {
    started: Option<Instant>,
    layers: Option<intro::Layers>,
}

/// The notification on show. `open` runs from 0 to 1 and back.
struct Shown {
    note: notify::Note,
    icon: Option<ID2D1Bitmap>,
    /// The sender. The app's icon then goes small in its corner.
    photo: Option<ID2D1Bitmap>,
    since: Instant,
    open: f32,
    /// Width of the card when open, on its way to `goal`.
    full: f32,
    leaving: bool,
}

impl Shown {
    fn goal(&self) -> f32 {
        if self.note.buttons.is_empty() {
            layout::NOTE_W
        } else {
            layout::CALL_W
        }
    }

    fn width(&self) -> f32 {
        layout::note_width(self.open, self.full)
    }
}

struct Dock {
    note: Option<Shown>,
    waiting: std::collections::VecDeque<notify::Note>,
    /// A call or an alarm, which goes before all others.
    call: Option<notify::Note>,
    born: Instant,
    /// Time to slide away again after a notification over something full-screen.
    leave_at: Instant,
    /// Our own Quick Settings rather than Windows' flyout.
    own_quick: bool,
    /// Our own Start menu rather than Windows'.
    own_start: bool,
    intro: Option<Intro>,
    still: Option<still::Still>,
    hide: bool,
    covered: bool,
    slide: f32,
    stay_until: Instant,
    hwnd: HWND,
    canvas: Canvas,
    monitor: RECT,
    /// Pixels per dip, and the same times the icon-size setting. The dock itself uses `scale`.
    dpi: f32,
    scale: f32,
    icon: f32,
    magnify: f32,
    theme: Theme,
    pins: Vec<App>,
    windows: Windows,
    items: Vec<Item>,
    bitmaps: HashMap<String, Option<ID2D1Bitmap>>,
    plan: Plan,
    zooming: bool,
    mouse: (f32, f32),
    hover: bool,
    amount: f32,
    last_frame: Instant,
    clock: (String, String),
    battery: Option<(u8, bool)>,
    weather: Option<Weather>,
    track: Option<Track>,
    art: Option<ID2D1Bitmap>,
    player: Option<Sender<Command>>,
    progress_at: Instant,
    hidden: bool,
    peek: Option<Instant>,
    bin_checked: Instant,
}

impl Dock {
    fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let (icon, magnify) =
            (settings::number("icon-size", 24.0, 96.0), settings::number("magnify", 100.0, 250.0) / 100.0);
        let (monitor, dpi) = metrics();
        let scale = dpi * icon / ICON;
        let mut d = Dock {
            own_quick: settings::number("quick", 0.0, 1.0) > 0.0,
            own_start: settings::number("start", 0.0, 1.0) > 0.0,
            note: None,
            waiting: Default::default(),
            call: None,
            leave_at: Instant::now(),
            born: Instant::now(),
            still: None,
            intro: (settings::number("intro", 0.0, 1.0) > 0.0).then(Intro::default),
            hide: settings::number("hide", 0.0, 1.0) > 0.0,
            covered: false,
            slide: 0.0,
            stay_until: Instant::now(),
            hwnd,
            canvas: Canvas::new(1, 1, scale)?,
            monitor,
            dpi,
            scale,
            icon,
            magnify,
            theme: theme(),
            pins: apps::load_pins(),
            windows: Windows::default(),
            items: vec![],
            bitmaps: HashMap::new(),
            plan: Plan::default(),
            zooming: false,
            mouse: (0.0, 0.0),
            hover: false,
            amount: 0.0,
            last_frame: Instant::now(),
            clock: local_clock(),
            battery: battery(),
            weather: None,
            track: None,
            art: None,
            player: None,
            progress_at: Instant::now(),
            hidden: false,
            peek: None,
            bin_checked: Instant::now(),
        };
        d.sync_widgets();
        d.resize()?;
        Ok(d)
    }

    fn px(&self, dip: f32) -> f32 {
        dip * self.scale
    }

    /// Everything that depends on the monitor's size or DPI.
    fn resize(&mut self) -> windows::core::Result<()> {
        (self.monitor, self.dpi) = metrics();
        self.scale = self.dpi * self.icon / ICON;
        // Room for the largest icon, a full hop and the name label above it.
        let h = self.px(MARGIN + PANEL_H + ICON * (self.magnify - 1.0) + ICON * 0.45 + 34.0).ceil() as i32;
        self.canvas = Canvas::new(1, h, self.scale)?;
        self.theme = theme();
        self.bitmaps.clear();
        self.load_art();
        if let Some(n) = self.note.take() {
            self.show_note(n.note, n.open, n.full); // its icon belonged to the old canvas
        }
        self.refresh();
        Ok(())
    }

    fn compact(&self) -> bool {
        layout::compact(self.items.iter().filter(|i| i.kind == Kind::App).count())
    }

    fn arrange(&self, p: &Pointer) -> Plan {
        let parts: Vec<Part> = self
            .items
            .iter()
            .map(|i| match i.kind {
                Kind::Clock => Part::Card(108.0),
                Kind::Weather => Part::Card(84.0 + 36.0 * self.weather.as_ref().map_or(0, |w| w.days.len()) as f32),
                Kind::Battery => Part::Card(CARD_H + 2.0),
                Kind::Music => Part::Card(layout::MUSIC_W),
                Kind::Note => Part::Card(self.note.as_ref().map_or(0.0, Shown::width)),
                _ => Part::Icon,
            })
            .collect();
        layout::arrange(&parts, self.compact(), self.canvas.w as f32, self.scale, p)
    }

    /// Top of the panel within the canvas.
    fn top(&self) -> f32 {
        self.canvas.h as f32 + self.drop() - self.px(MARGIN + PANEL_H)
    }

    fn hit(&self, at: (f32, f32)) -> Option<usize> {
        self.plan.hit(at.0, at.1 - self.top())
    }

    /// Left edge of the canvas on screen.
    fn left(&self) -> i32 {
        (self.monitor.left + self.monitor.right - self.canvas.w) / 2
    }

    fn load_art(&mut self) {
        self.art = self.track.as_ref().and_then(|t| t.art.as_ref()).and_then(|a| self.canvas.bitmap(a));
    }

    /// Pick up what the weather and media threads found.
    fn sync_widgets(&mut self) {
        self.weather = weather::LATEST.lock().unwrap().clone();
        self.track = media::LATEST.lock().unwrap().clone();
        self.load_art();
    }

    /// Everything a repaint would show about the apps.
    fn snapshot(&self) -> (isize, Vec<(String, usize, bool)>) {
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        let active = if self.items.iter().any(|i| i.windows.contains(&fg)) { fg } else { 0 };
        (active, self.items.iter().map(|i| (i.key.clone(), i.windows.len(), i.bounce.is_some())).collect())
    }

    /// How far the dock has sunk below the screen edge, in pixels.
    fn drop(&self) -> f32 {
        self.slide * self.px(MARGIN + PANEL_H + 2.0)
    }

    /// Where the dock should be: false on screen, true tucked away.
    fn away(&self) -> bool {
        self.hide && self.covered && !self.hover && self.note.is_none() && self.intro.is_none() && Instant::now() >= self.stay_until
            && !self.items.iter().any(|i| i.bounce.is_some())
            // Quick Settings opens right above its button: stay while it is up.
            && !quick::is_open()
            && !start::is_open()
            && apps::class_name(unsafe { GetForegroundWindow() }) != "ControlCenterWindow"
    }

    /// Is an app window lying under the dock's resting place?
    fn is_covered(&self) -> bool {
        let (half, mid) = ((self.arrange(&Pointer::NONE).w / 2.0) as i32, (self.monitor.left + self.monitor.right) / 2);
        let top = self.monitor.bottom - self.px(MARGIN + PANEL_H) as i32;
        self.items.iter().flat_map(|i| &i.windows).any(|w| unsafe {
            let (h, mut r) = (hwnd(*w), RECT::default());
            !IsIconic(h).as_bool()
                && !apps::is_cloaked(*w)
                && DwmGetWindowAttribute(
                    h,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut r as *mut _ as *mut _,
                    size_of::<RECT>() as u32,
                )
                .is_ok()
                && r.bottom > top
                && r.top < self.monitor.bottom
                && r.right > mid - half
                && r.left < mid + half
        })
    }

    fn refresh(&mut self) {
        let open = self.windows.list();
        if let Some(i) = &mut self.intro {
            i.layers = None; // the icons may be about to change
        }
        let old = std::mem::take(&mut self.items);
        let item = |kind, name: &str| Item {
            kind,
            app: None,
            key: String::new(),
            name: name.into(),
            pinned: true,
            windows: vec![],
            bounce: None,
            zoom: 0.0,
        };
        let mut items = vec![item(Kind::Clock, "Notifications")];
        if let Some(w) = &self.weather {
            items.push(item(Kind::Weather, &format!("{} · {}", w.city, w.sky.name())));
        }
        items.push(item(Kind::Start, "Start"));
        for p in &self.pins {
            items.push(Item { app: Some(p.clone()), key: p.id.key(), name: p.name.clone(), ..item(Kind::App, "") });
        }
        // Unpinned apps keep the order they were opened in.
        for o in old.iter().filter(|o| o.kind == Kind::App) {
            if !items.iter().any(|i| i.key == o.key) {
                items.push(Item {
                    app: o.app.clone(),
                    key: o.key.clone(),
                    name: o.name.clone(),
                    pinned: false,
                    ..item(Kind::App, "")
                });
            }
        }
        for win in &open {
            // An exact app-id match beats sharing an exe.
            let exact = items.iter().position(|i| {
                i.app.as_ref().is_some_and(|a| !a.id.aumid.is_empty() && a.id.aumid.eq_ignore_ascii_case(&win.id.aumid))
            });
            let slot = exact.or_else(|| items.iter().position(|i| i.app.as_ref().is_some_and(|a| a.id.owns(&win.id))));
            match slot {
                Some(n) => items[n].windows.push(win.hwnd),
                None => {
                    let a = apps::app_for(&win.id);
                    items.push(Item {
                        key: a.id.key(),
                        name: a.name.clone(),
                        app: Some(a),
                        pinned: false,
                        windows: vec![win.hwnd],
                        ..item(Kind::App, "")
                    });
                }
            }
        }
        items.retain(|i| i.pinned || !i.windows.is_empty());
        for i in items.iter_mut().filter(|i| i.kind == Kind::App) {
            if let Some(o) = old.iter().find(|o| o.kind == Kind::App && o.key == i.key) {
                // Bounce until a window appears.
                i.bounce = o.bounce.filter(|_| i.windows.len() <= o.windows.len());
            }
        }
        items.push(item(Kind::Bin, "Recycle Bin"));
        items.push(item(Kind::Status, "Quick Settings"));
        if self.battery.is_some() {
            items.push(item(Kind::Battery, "Battery"));
        }
        if self.track.is_some() {
            items.push(item(Kind::Music, "Now playing"));
        }
        if self.note.is_some() {
            items.push(item(Kind::Note, "Notification"));
        }
        for i in items.iter_mut() {
            i.zoom = old.iter().find(|o| o.kind == i.kind && o.key == i.key).map_or(0.0, |o| o.zoom);
        }
        self.items = items;
        self.load_bitmaps();
        // Only as wide as the dock can get, plus room for a long label: repaint cost follows area.
        let grows = self.note.as_ref().map_or(0.0, |n| layout::note_width(1.0, n.goal().max(n.full)) - n.width());
        let w = self.arrange(&Pointer::NONE).w + self.px(grows + layout::REACH * 2.0 * (self.magnify - 1.0) + 240.0);
        let _ = self.canvas.set_width((w.ceil() as i32).min(self.monitor.right - self.monitor.left));
    }

    fn load_bitmaps(&mut self) {
        let size = self.px(ICON * self.magnify).round() as usize;
        for i in &self.items {
            let (key, target) = match i.kind {
                Kind::Status => ("*quick".to_string(), String::new()),
                Kind::Start => ("*start".to_string(), String::new()),
                Kind::Bin => ("*bin".to_string(), BIN.to_string()),
                Kind::App => (i.key.clone(), i.app.as_ref().unwrap().target.clone()),
                _ => continue,
            };
            if self.bitmaps.contains_key(&key) {
                continue;
            }
            let tile = match i.kind {
                Kind::Start => Some(icons::launchpad_tile(size)),
                Kind::Status => Some(icons::switches_tile(size)),
                Kind::Bin => icons::bare_tile(&target, size),
                _ => icons::app_tile(&target, size),
            };
            self.bitmaps.insert(key, tile.and_then(|t| self.canvas.bitmap(&t)));
        }
    }

    fn bitmap(&self, i: &Item) -> Option<&ID2D1Bitmap> {
        let key = match i.kind {
            Kind::Start => "*start",
            Kind::Bin => "*bin",
            Kind::Status => "*quick",
            _ => &i.key,
        };
        self.bitmaps.get(key).and_then(|b| b.as_ref())
    }

    fn hold_still(&mut self, switcher: HWND) {
        // Nothing to hold while it is out of sight or still arriving.
        if self.hidden || self.slide >= 1.0 || self.intro.is_some() {
            return;
        }
        let at = self.place();
        if let Some(old) = self.still.take() {
            old.end(self.hwnd, &self.canvas, at, true);
        }
        self.still = still::Still::begin(switcher, self.hwnd, &self.canvas, at).ok();
    }

    /// True when the desktops have just come to rest and the dock is itself again.
    fn keep_still(&mut self) -> bool {
        let at = self.place();
        let over = self.still.as_mut().is_some_and(|s| !s.keep(&self.canvas, at));
        if over {
            self.still.take().unwrap().end(self.hwnd, &self.canvas, at, !self.hidden);
            self.sync_widgets(); // news that arrived meanwhile
            self.sync_notes();
            self.update_visibility();
        }
        over
    }

    /// Where the dock's window goes.
    fn place(&self) -> (i32, i32) {
        (self.left(), self.monitor.bottom - self.canvas.h)
    }

    fn animating(&self) -> bool {
        !self.hidden
            && self.still.is_none()
            && (self.intro.is_some()
                || self.slide != self.away() as u8 as f32
                || (self.hover && self.amount < 1.0)
                || (!self.hover && self.amount > 0.0)
                || self.zooming
                || self.note.as_ref().is_some_and(|n| n.open != !n.leaving as u8 as f32 || n.full != n.goal())
                || self.items.iter().any(|i| i.bounce.is_some()))
    }

    fn update_visibility(&mut self) {
        if self.still.is_some() {
            return; // the dock is hidden on purpose, and what covers it is in motion
        }
        let full = fullscreen(&self.monitor);
        self.covered = full || self.is_covered();
        // A notification calls the dock up even over something full-screen.
        let called =
            self.note.is_some() || self.call.is_some() || !self.waiting.is_empty() || Instant::now() < self.leave_at;
        let hide = self.peek.is_some() || (full && !called);
        if hide != self.hidden {
            if full && self.hide {
                self.slide = 1.0; // comes up from the edge
            }
            self.hidden = hide;
            let _ = unsafe { ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
        }
    }

    /// Housekeeping, four times a second. True if something visible changed.
    fn tick(&mut self) -> bool {
        if let Some(since) = self.peek {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            let class = apps::class_name(unsafe { GetForegroundWindow() });
            let busy = p.y > self.monitor.bottom - self.px(60.0) as i32
                || matches!(
                    class.as_str(),
                    "Shell_TrayWnd" | "TopLevelWindowForXamlIslands" | "NotifyIconOverflowWindow" | "#32768"
                );
            if busy {
                self.peek = Some(Instant::now());
            } else if since.elapsed() > Duration::from_secs(4) {
                self.set_peek(false);
            }
        }
        self.update_visibility();
        let noted = self.step_notes();
        let (clock, bat) = (local_clock(), battery());
        let mut changed = noted || clock != self.clock || bat != self.battery;
        let card_changed = bat.is_some() != self.battery.is_some();
        (self.clock, self.battery) = (clock, bat);
        if card_changed {
            self.refresh();
        }
        // The progress bar moves once a second, and only while there is one to see.
        let moving = self.track.as_ref().is_some_and(|t| t.playing && t.time.length > 0);
        if moving && self.slide < 1.0 && !self.hidden && self.progress_at.elapsed() >= Duration::from_millis(990) {
            self.progress_at = Instant::now();
            changed = true;
        }
        if self.bin_checked.elapsed() > Duration::from_secs(30) {
            self.bin_checked = Instant::now();
            self.bitmaps.remove("*bin");
            self.load_bitmaps();
            changed = true;
        }
        if self.items.iter().any(|i| i.windows.iter().any(|h| !apps::alive(hwnd(*h)))) {
            self.refresh();
            changed = true;
        }
        changed
    }
}

/// Run the dock until it is told to stop.
pub fn run() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;

        TASKBAR_CREATED.set(RegisterWindowMessageA(s!("TaskbarCreated")));
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            lpszClassName: w!("MacDockWnd"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("MacDockWnd"),
            w!("Dock"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst),
            None,
        )?;
        MAIN.set(h.0 as isize);
        let main = h.0 as isize;
        let tell = move || {
            let _ = PostMessageW(Some(hwnd(main)), WM_WIDGETS, WPARAM(0), LPARAM(0));
        };
        let city = settings::get("city");
        if !city.is_empty() {
            weather::start(city, tell);
        }
        let art = (46.0 * metrics().1 * settings::number("icon-size", 24.0, 96.0) / ICON).round() as usize;
        let player = media::start(art, tell);
        // A moment for the music card, so it takes part in the opening animation.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(350) && media::LATEST.lock().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut dock = Dock::new(h)?;
        if settings::number("notifications", 0.0, 1.0) > 0.0 {
            notify::start(tell);
        }
        dock.player = Some(player);
        lid::start(settings::number("lid", 0.0, 4000.0));
        if dock.own_quick {
            quick::start(main);
        }
        if dock.own_start {
            start::start(main);
        }
        dock.paint();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        // Only now that there is a dock to use instead.
        taskbar::take();
        let settings_from = settings::changed();
        let mut again = false;

        let hooks: Vec<HWINEVENTHOOK> = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ]
        .iter()
        .map(|(a, b)| SetWinEventHook(*a, *b, None, Some(on_win_event), 0, 0, WINEVENT_OUTOFCONTEXT))
        .collect();

        let mut refresh_at: Option<Instant> = None;
        let mut next_tick = Instant::now();
        let mut tidy_at = Some((Instant::now() + Duration::from_secs(15), true));
        let mut dirty = false;
        let mut seen = dock.snapshot();
        'run: loop {
            let now = Instant::now();
            let animating = dock.animating();
            let lit = dock.lit();
            let wait = if dock.still.is_some() {
                6
            } else if animating || dirty {
                0
            } else {
                let next = refresh_at.map_or(next_tick, |r| r.min(next_tick));
                let next = if lit { next.min(dock.last_frame + dock.light_every()) } else { next };
                next.saturating_duration_since(now).as_millis() as u32 + 1
            };
            if wait > 0 {
                MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for e in EVENTS.take() {
                match e {
                    Ev::Move(x) => {
                        dirty |= x != dock.mouse || !dock.hover;
                        (dock.mouse, dock.hover) = (x, true);
                    }
                    Ev::Leave => {
                        dock.hover = false;
                        dock.stay_until = dock.stay_until.max(Instant::now() + Duration::from_millis(400));
                        dirty = true;
                    }
                    Ev::Click(x) => dock.click(x),
                    Ev::Middle(x) => {
                        if let Some(n) = dock.hit(x) {
                            dock.launch(n);
                        }
                    }
                    Ev::Right(x) => dock.menu(x),
                    // Opening one app fires dozens of events: handle them together.
                    Ev::Refresh => refresh_at = refresh_at.or(Some(Instant::now() + Duration::from_millis(80))),
                    Ev::Widgets if dock.still.is_some() => refresh_at = refresh_at.or(Some(Instant::now())),
                    Ev::Widgets => {
                        dock.sync_widgets();
                        dock.sync_notes();
                        dock.update_visibility();
                        dock.step_notes();
                        dock.refresh();
                        dirty = true;
                    }
                    Ev::Rebuild => {
                        if let Some(s) = dock.still.take() {
                            s.end(dock.hwnd, &dock.canvas, dock.place(), true);
                        }
                        dock.resize()?;
                        dirty = true;
                    }
                    Ev::QuickSettings => dock.place_quick_settings(),
                    Ev::Theme => {
                        let next = theme();
                        if next != dock.theme {
                            dock.theme = next;
                            dirty = true;
                        }
                    }

                    Ev::WinA => dock.quick_settings(),
                    Ev::WinTap => dock.start_menu(),
                    Ev::PinWanted => {
                        dock.pin_wanted();
                        dirty = true;
                    }
                    Ev::Sliding(h) => dock.hold_still(hwnd(h)),
                    Ev::Quit => break 'run,
                }
            }
            dirty |= dock.keep_still();
            let now = Instant::now();
            // A refresh may resize the image, which must stay as it is while it is held still.
            if dock.still.is_none() && refresh_at.is_some_and(|t| t <= now) {
                refresh_at = None;
                dock.refresh();
                dock.update_visibility();
                let now = dock.snapshot();
                dirty |= now != seen;
                seen = now;
            }
            if dock.still.is_none() && next_tick <= now {
                next_tick = now + Duration::from_millis(250);
                dirty |= dock.tick();
                let first = tidy_at.is_some_and(|t| t.1);
                if quick::is_open() || start::is_open() || dock.note.is_some() {
                    tidy_at = Some((now + Duration::from_secs(8), first));
                } else if tidy_at.is_some_and(|t| t.0 <= now) {
                    tidy_at = None;
                    std::thread::spawn(move || tidy(first));
                }
                if settings::changed() != settings_from {
                    again = true;
                    break 'run;
                }
            }
            if dock.still.is_some() {
                continue; // what changed meanwhile is drawn when it ends
            }
            let glow = dock.lit() && dock.last_frame.elapsed() >= dock.light_every();
            if (dirty || glow || dock.animating()) && !dock.hidden {
                if !animating {
                    dock.last_frame = now;
                }
                dock.paint();
                let _ = DwmFlush(); // one frame per screen refresh
            }
            dirty = false;
        }
        for k in hooks {
            let _ = UnhookWinEvent(k);
        }
        if dock.peek.is_some() {
            dock.set_peek(false);
        }
        let _ = DestroyWindow(h);
        if again {
            // The taskbar stays away: the guard starts the next dock in a moment.
            std::process::exit(guard::AGAIN);
        }
        taskbar::give_back();
    }
    Ok(())
}
