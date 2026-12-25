//! A context menu in the Windows 11 style: rounded, with section titles and icons.

use crate::ui::design;
use crate::ui::icons::Tile;
use crate::ui::render::{rect, Canvas, Rgba};
use std::cell::RefCell;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Icon {
    None,
    Image(Tile),
    Glyph(char),
}

pub enum Row {
    Title(String),
    Line,
    Item(String, Icon),
}

pub struct Look {
    pub panel: Rgba,
    pub border: Rgba,
    pub ink: Rgba,
}

const EDGE: f32 = 16.0; // transparent margin that holds the shadow
const PAD: f32 = design::INSET;
const TEXT_X: f32 = 42.0;

enum Ev {
    Move(f32),
    Leave,
    Up(f32),
    Key(u16),
}

thread_local!(static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(vec![]) });

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
    let e = match m {
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut t) };
            Ev::Move(y)
        }
        WM_MOUSELEAVE => Ev::Leave,
        WM_LBUTTONUP | WM_RBUTTONUP => Ev::Up(y),
        WM_KEYDOWN => Ev::Key(wp.0 as u16),
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    };
    EVENTS.with_borrow_mut(|q| q.push(e));
    LRESULT(0)
}

fn height(r: &Row) -> f32 {
    match r {
        Row::Title(_) => 30.0,
        Row::Line => 9.0,
        Row::Item(..) => 34.0,
    }
}

pub struct Menu<'a> {
    rows: &'a [Row],
    canvas: Canvas,
    images: Vec<Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap>>,
    look: Look,
    scale: f32,
}

impl<'a> Menu<'a> {
    pub fn new(rows: &'a [Row], look: Look, scale: f32) -> windows::core::Result<Self> {
        let probe = Canvas::new(1, 1, scale)?;
        let widest = rows
            .iter()
            .map(|r| match r {
                Row::Item(t, _) => probe.text_width(t, &probe.row) / scale,
                Row::Title(t) => probe.text_width(t, &probe.head) / scale - 26.0,
                Row::Line => 0.0,
            })
            .fold(0.0, f32::max);
        let w = (widest + TEXT_X + 22.0).clamp(210.0, 340.0) + EDGE * 2.0;
        let h = rows.iter().map(height).sum::<f32>() + (PAD + EDGE) * 2.0;
        let canvas = Canvas::new((w * scale).ceil() as i32, (h * scale).ceil() as i32, scale)?;
        let images =
            rows.iter().map(|r| if let Row::Item(_, Icon::Image(t)) = r { canvas.bitmap(t) } else { None }).collect();
        Ok(Menu { rows, canvas, images, look, scale })
    }

    pub fn row_at(&self, y: f32) -> Option<usize> {
        let mut top = (EDGE + PAD) * self.scale;
        for (n, r) in self.rows.iter().enumerate() {
            let next = top + height(r) * self.scale;
            if y >= top && y < next {
                return matches!(r, Row::Item(..)).then_some(n);
            }
            top = next;
        }
        None
    }

    pub fn draw(&self, hot: Option<usize>) -> windows::core::Result<()> {
        let (s, c, l) = (self.scale, &self.canvas, &self.look);
        c.begin()?;
        let (x, w) = (EDGE * s, c.w as f32 - EDGE * 2.0 * s);
        let h = c.h as f32 - EDGE * 2.0 * s;
        let look = design::Look {
            panel: l.panel,
            border: l.border,
            ink: l.ink,
            card: l.panel,
            card_edge: l.border,
            pop: l.panel,
        };
        let b = design::Brush { c, s, look: &look, a: 1.0 };
        b.shadow(rect(x, x, w, h), design::CARD_R);
        c.round(rect(x, x, w, h), design::CARD_R * s, (l.panel.0, l.panel.1, l.panel.2, 1.0), Some(l.border));
        let faint = |a: f32| (l.ink.0, l.ink.1, l.ink.2, a);
        let mut y = (EDGE + PAD) * s;
        for (n, r) in self.rows.iter().enumerate() {
            let rh = height(r) * s;
            match r {
                Row::Title(t) => c.text(
                    t,
                    &c.head,
                    rect(x + 14.0 * s, y + 3.0 * s, w - 28.0 * s, rh - 3.0 * s),
                    faint(design::QUIET),
                ),
                Row::Line => c.round(rect(x + 14.0 * s, y + 4.0 * s, w - 28.0 * s, 1.0), 0.0, faint(0.12), None),
                Row::Item(t, icon) => {
                    if hot == Some(n) {
                        b.mark(rect(x + PAD * s, y, w - PAD * 2.0 * s, rh), design::INNER_R, 1.2, false);
                    }
                    let at = rect(
                        (x + 14.0 * s).round(),
                        (y + rh / 2.0 - 8.0 * s).round(),
                        (16.0 * s).round(),
                        (16.0 * s).round(),
                    );
                    match (icon, &self.images[n]) {
                        (Icon::Image(_), Some(b)) => c.image(b, at, 1.0),
                        (Icon::Glyph(g), _) => {
                            c.text(&g.to_string(), &c.glyph, rect(at.left - 4.0 * s, y, 24.0 * s, rh), faint(0.9))
                        }
                        _ => {}
                    }
                    c.text(t, &c.row, rect(x + TEXT_X * s, y, w - (TEXT_X + 12.0) * s, rh), l.ink);
                }
            }
            y += rh;
        }
        c.end()
    }

    #[cfg(test)]
    pub fn canvas(&mut self) -> &mut Canvas {
        &mut self.canvas
    }

    fn step(&self, from: Option<usize>, down: bool) -> Option<usize> {
        let n = self.rows.len();
        let mut at = from.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            at = if down { (at + 1) % n } else { (at + n - 1) % n };
            if matches!(self.rows[at], Row::Item(..)) {
                return Some(at);
            }
        }
        None
    }

    /// Show centred on `x`, ending at `bottom`, until something is picked. Gives up when focus
    /// moves elsewhere or `interrupted` says so.
    pub fn run(&self, x: i32, bottom: i32, monitor: &RECT, interrupted: impl Fn() -> bool) -> Option<usize> {
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst,
                lpszClassName: w!("MacDockMenu"),
                hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
                ..Default::default()
            };
            RegisterClassW(&class); // fails harmlessly the second time
            let h = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("MacDockMenu"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(inst),
                None,
            )
            .ok()?;
            EVENTS.take();
            let edge = (EDGE * self.scale) as i32;
            let (cw, ch) = (self.canvas.w, self.canvas.h);
            let left = (x - cw / 2)
                .clamp(monitor.left - edge + 4, (monitor.right - cw + edge - 4).max(monitor.left - edge + 4));
            let top = (bottom - ch + edge).max(monitor.top - edge);
            let mut hot = None;
            let paint = |hot| {
                if self.draw(hot).is_ok() {
                    let _ = self.canvas.present(h, left, top);
                }
            };
            paint(hot);
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);

            let opened = Instant::now();
            let mut focused = false;
            let mut picked = None;
            'open: loop {
                MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let was = hot;
                for e in EVENTS.take() {
                    match e {
                        Ev::Move(y) => hot = self.row_at(y),
                        Ev::Leave => hot = None,
                        Ev::Up(y) => {
                            if let Some(n) = self.row_at(y) {
                                picked = Some(n);
                                break 'open;
                            }
                        }
                        Ev::Key(k) => match VIRTUAL_KEY(k) {
                            VK_DOWN => hot = self.step(hot, true),
                            VK_UP => hot = self.step(hot, false),
                            VK_ESCAPE => break 'open,
                            VK_RETURN | VK_SPACE if hot.is_some() => {
                                picked = hot;
                                break 'open;
                            }
                            _ => {}
                        },
                    }
                }
                if hot != was {
                    paint(hot);
                }
                let mine = GetForegroundWindow() == h;
                focused |= mine;
                if interrupted() || (!mine && (focused || opened.elapsed().as_millis() > 400)) {
                    break;
                }
            }
            // Focus goes back to the previous window on its own when this one, which owns it, hides.
            let _ = DestroyWindow(h);
            picked
        }
    }
}
