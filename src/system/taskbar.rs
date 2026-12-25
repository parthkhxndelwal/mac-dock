//! Puts the Windows taskbar away while the dock runs, and always gives it back.

use crate::settings;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static AWAY: AtomicBool = AtomicBool::new(false);
/// Also hide the name Windows shows after switching desktops.
static NO_NAME: AtomicBool = AtomicBool::new(false);
static KEEPER: AtomicU32 = AtomicU32::new(0);
const EXPLORER_BACK: u32 = WM_APP + 1;

pub fn window() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).ok() }
}

fn state(message: u32, value: u32) -> u32 {
    let mut d = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: window().unwrap_or_default(),
        lParam: LPARAM(value as isize),
        ..Default::default()
    };
    unsafe { SHAppBarMessage(message, &mut d) as u32 }
}

fn note() -> std::path::PathBuf {
    settings::folder().join("taskbar-state")
}

/// Hide it, and keep it hidden. A hidden taskbar still reserves its strip of the screen unless it
/// is in auto-hide. That is a real Windows setting, so the user's own choice goes into a file
/// first, where it survives even a crash.
pub fn take() {
    if !note().exists() {
        let _ = std::fs::create_dir_all(settings::folder());
        if std::fs::write(note(), state(ABM_GETSTATE, 0).to_string()).is_err() {
            return; // could not promise to undo it, so do not start
        }
    }
    NO_NAME.store(settings::number("desktop-name", 0.0, 1.0) == 0.0, Ordering::SeqCst);
    AWAY.store(true, Ordering::SeqCst);
    put_away();
    state(ABM_SETSTATE, ABS_AUTOHIDE);
    if KEEPER.load(Ordering::SeqCst) == 0 {
        std::thread::spawn(keep);
    }
}

/// Bring it back exactly as it was. Safe to call at any time, from any process.
pub fn give_back() {
    AWAY.store(false, Ordering::SeqCst);
    if let Ok(was) = std::fs::read_to_string(note()) {
        state(ABM_SETSTATE, was.trim().parse().unwrap_or(0));
        let _ = std::fs::remove_file(note());
    }
    show(true);
}

/// Show it for a while without giving it back, or put it away again.
pub fn peek(on: bool) {
    AWAY.store(!on, Ordering::SeqCst);
    show(on);
}

/// Explorer restarted, so this is a new taskbar.
pub fn explorer_back() {
    let _ = unsafe { PostThreadMessageW(KEEPER.load(Ordering::SeqCst), EXPLORER_BACK, WPARAM(0), LPARAM(0)) };
}

fn show(on: bool) {
    if let Some(h) = window() {
        let _ = unsafe { ShowWindowAsync(h, if on { SW_SHOWNA } else { SW_HIDE }) };
    }
}

fn put_away() {
    if AWAY.load(Ordering::SeqCst) && window().is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool()) {
        show(false);
    }
}

unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 {
        return;
    }
    if Some(h) == window() {
        put_away();
    } else if NO_NAME.load(Ordering::SeqCst) && crate::system::apps::class_name(h) == "XamlExplorerHostIslandWindow" {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        if is_desktop_name(
            r,
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        ) {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}

/// Windows uses the same kind of window for app switching and Task View, which fill the screen and
/// must stay. The desktop's name is a small chip, centred near the bottom, that takes no focus.
fn is_desktop_name(r: RECT, style: u32, w: i32, h: i32) -> bool {
    let (wide, tall) = (r.right - r.left, r.bottom - r.top);
    style & WS_EX_NOACTIVATE.0 != 0
        && wide > 0
        && wide < w / 2
        && tall < h / 6
        && r.top > h * 2 / 3
        && ((r.left + r.right) / 2 - w / 2).abs() <= 4
}

/// Explorer shows the taskbar at every opportunity, such as the Start menu. This runs on a thread
/// of its own, listening only to Explorer, so it answers before the next frame.
fn keep() {
    unsafe {
        KEEPER.store(GetCurrentThreadId(), Ordering::SeqCst);
        let listen = || {
            let mut explorer = 0;
            if let Some(h) = window() {
                GetWindowThreadProcessId(h, Some(&mut explorer));
            }
            SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), explorer, 0, WINEVENT_OUTOFCONTEXT)
        };
        let mut hook = listen();
        SetTimer(None, 0, 1000, None); // in case an event is ever missed
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == EXPLORER_BACK {
                let _ = UnhookWinEvent(hook);
                hook = listen();
                if AWAY.load(Ordering::SeqCst) {
                    state(ABM_SETSTATE, ABS_AUTOHIDE);
                }
            }
            put_away();
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_desktop_name_is_hidden() {
        let r = |l: i32, t: i32, w: i32, h: i32| RECT { left: l, top: t, right: l + w, bottom: t + h };
        // As seen on this laptop, at 100% and at 125%.
        assert!(is_desktop_name(r(683, 803, 169, 61), 0x820_0088, 1536, 864));
        assert!(is_desktop_name(r(854, 1004, 211, 76), 0x820_0088, 1920, 1080));
        assert!(!is_desktop_name(r(0, 0, 1536, 864), 0x20_0088, 1536, 864), "app switching");
        assert!(!is_desktop_name(r(300, 700, 220, 120), 0x820_0088, 1536, 864), "a taskbar preview");
        assert!(!is_desktop_name(r(683, 10, 169, 61), 0x820_0088, 1536, 864), "something at the top");
    }
}
