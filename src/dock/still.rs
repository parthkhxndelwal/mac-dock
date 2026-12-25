//! Keeps the dock in place while Windows slides from one desktop to the next.
//!
//! Windows slides pictures of whole desktops across a window of its own, the switcher, and the dock
//! is in every picture. So the dock steps aside, and a stand-in with the same image lies on the
//! switcher. Windows adds what it finds there to the pictures whenever it takes a new one, but only
//! windows that exist by then: a stand-in replaced often enough never gets into any.

use crate::ui::render::Canvas;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const RENEW: Duration = Duration::from_millis(30);
/// No swipe lasts this long. If the end was missed, the dock must still come back.
const LIMIT: Duration = Duration::from_secs(30);

pub fn is_switcher(class: &str) -> bool {
    class.starts_with("VirtualDesktop") && class.ends_with("Switcher")
}

pub struct Still {
    switcher: HWND,
    stand_in: HWND,
    renewed: Instant,
    since: Instant,
}

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn make(owner: HWND) -> Result<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            lpszClassName: w!("MacDockStill"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly after the first time
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        CreateWindowExW(ex, w!("MacDockStill"), w!(""), WS_POPUP, 0, 0, 1, 1, Some(owner), None, Some(inst), None)
    }
}

/// Show one window and hide another in the same screen refresh, so that neither a gap nor both at
/// once is ever seen.
fn trade(show: HWND, hide: HWND) {
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let done = unsafe {
        BeginDeferWindowPos(2)
            .and_then(|d| DeferWindowPos(d, show, Some(HWND_TOPMOST), 0, 0, 0, 0, keep | SWP_SHOWWINDOW))
            .and_then(|d| DeferWindowPos(d, hide, None, 0, 0, 0, 0, keep | SWP_NOZORDER | SWP_HIDEWINDOW))
            .and_then(|d| EndDeferWindowPos(d))
    };
    if done.is_err() {
        unsafe {
            let _ = ShowWindow(show, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hide, SW_HIDE);
        }
    }
}

impl Still {
    /// `dock` is replaced by a stand-in showing `image` at `at`.
    pub fn begin(switcher: HWND, dock: HWND, image: &Canvas, at: (i32, i32)) -> Result<Still> {
        let stand_in = make(switcher)?;
        let ready = image.present(stand_in, at.0, at.1).and_then(|_| {
            trade(stand_in, dock);
            // Its last image may be used in a picture even while it is hidden.
            let empty = Canvas::new(1, 1, 1.0)?;
            empty.begin()?;
            empty.end()?;
            empty.present(dock, at.0, at.1)
        });
        let now = Instant::now();
        let s = Still { switcher, stand_in, renewed: now, since: now };
        match ready {
            Ok(()) => Ok(s),
            Err(e) => {
                s.end(dock, image, at, true);
                Err(e)
            }
        }
    }

    /// Call often. False once the desktops have stopped moving.
    pub fn keep(&mut self, image: &Canvas, at: (i32, i32)) -> bool {
        if self.since.elapsed() > LIMIT
            || !unsafe { IsWindow(Some(self.switcher)).as_bool() && IsWindowVisible(self.switcher).as_bool() }
        {
            return false;
        }
        if self.renewed.elapsed() >= RENEW {
            self.renewed = Instant::now();
            if let Ok(new) = make(self.switcher) {
                if image.present(new, at.0, at.1).is_ok() {
                    trade(new, self.stand_in);
                    let _ = unsafe { DestroyWindow(std::mem::replace(&mut self.stand_in, new)) };
                } else {
                    let _ = unsafe { DestroyWindow(new) };
                }
            }
        }
        true
    }

    pub fn end(self, dock: HWND, image: &Canvas, at: (i32, i32), show: bool) {
        let _ = image.present(dock, at.0, at.1);
        if show {
            trade(dock, self.stand_in);
        }
        let _ = unsafe { DestroyWindow(self.stand_in) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_switchers() {
        assert!(is_switcher("VirtualDesktopGestureSwitcher") && is_switcher("VirtualDesktopHotkeySwitcher"));
        assert!(!is_switcher("XamlExplorerHostIslandWindow") && !is_switcher("Shell_TrayWnd"));
    }

    /// With windows that are never where anyone could see them.
    #[test]
    fn steps_aside_and_comes_back() {
        let shown = |h: HWND| unsafe { IsWindowVisible(h) }.as_bool();
        let far = (-30000, -30000);
        let (dock, switcher) = (make(HWND::default()).unwrap(), make(HWND::default()).unwrap());
        let image = Canvas::new(40, 20, 1.0).unwrap();
        image.present(dock, far.0, far.1).unwrap();
        image.present(switcher, far.0, far.1).unwrap();
        unsafe {
            let _ = ShowWindow(dock, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(switcher, SW_SHOWNOACTIVATE);
        }
        let mut s = Still::begin(switcher, dock, &image, far).unwrap();
        let first = s.stand_in;
        assert!(!shown(dock) && shown(first));
        assert!(s.keep(&image, far) && s.stand_in == first, "too early to replace");
        std::thread::sleep(RENEW);
        assert!(s.keep(&image, far) && s.stand_in != first && shown(s.stand_in));
        assert!(!unsafe { IsWindow(Some(first)) }.as_bool());
        let _ = unsafe { ShowWindow(switcher, SW_HIDE) };
        assert!(!s.keep(&image, far), "the switch is over");
        let last = s.stand_in;
        s.end(dock, &image, far, true);
        let mut r = RECT::default();
        unsafe { GetWindowRect(dock, &mut r).unwrap() };
        assert!(shown(dock) && r.right - r.left == 40 && !unsafe { IsWindow(Some(last)) }.as_bool());
        unsafe {
            let _ = DestroyWindow(dock);
            let _ = DestroyWindow(switcher);
        }
    }
}
