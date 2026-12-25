//! Win+A, Win+E and the keys typed into a password field.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Pass,
    Swallow,
    Open,
}

/// Decides what happens to the letter of Win+A or Win+E. It never touches the Windows key itself, so that always
/// reaches Windows as pressed and as released.
#[derive(Debug)]
pub struct KeyWatch {
    pub(super) letter: u16,
    pub(super) eating: bool,
}

impl KeyWatch {
    pub fn of(letter: VIRTUAL_KEY) -> Self {
        KeyWatch { letter: letter.0, eating: false }
    }

    /// `win`: a Windows key is held. `other`: Ctrl, Alt or Shift is. `ready`: we have something to open.
    pub fn key(&mut self, vk: u16, down: bool, win: bool, other: bool, ready: bool) -> Act {
        if vk != self.letter {
            return Act::Pass;
        }
        if self.eating {
            // Repeats, and the release that belongs to the press we took.
            self.eating = down;
            return Act::Swallow;
        }
        if down && win && !other && ready {
            self.eating = true;
            return Act::Open;
        }
        Act::Pass
    }
}

/// Marks our own Win+A, meant for Windows.
pub(super) const OURS: usize = 0x4D44_4B41;

pub(super) static UI: AtomicU32 = AtomicU32::new(0); // the panel's thread, 0 while it cannot be used
pub(super) static OPEN: AtomicBool = AtomicBool::new(false);
/// The panel has the keyboard, because something is being typed in it.
pub(super) static TYPING: AtomicBool = AtomicBool::new(false);
pub(super) static ESCAPING: AtomicBool = AtomicBool::new(false);
pub(super) static DOCK: AtomicIsize = AtomicIsize::new(0);
pub(super) static PLACE: Mutex<Option<Place>> = Mutex::new(None);

pub const WM_WIN_A: u32 = WM_APP + 4;
pub(super) const WM_TOGGLE: u32 = WM_APP + 10;
pub(super) const WM_SHUT: u32 = WM_APP + 11;
pub(super) const WM_CHANGED: u32 = WM_APP + 12;
pub(super) const WM_ESCAPE: u32 = WM_APP + 13;

pub(super) fn send(keys: &[(VIRTUAL_KEY, bool)], tag: usize) {
    let seq: Vec<INPUT> = keys
        .iter()
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: *vk,
                    dwFlags: if *up { KEYEVENTF_KEYUP } else { Default::default() },
                    dwExtraInfo: tag,
                    ..Default::default()
                },
            },
        })
        .collect();
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

/// Windows' own flyout, past our hook.
pub fn windows_flyout() {
    send(&[(VK_LWIN, false), (VK_A, false), (VK_A, true), (VK_LWIN, true)], OURS);
}

thread_local! {
    static WATCH: RefCell<KeyWatch> = RefCell::new(KeyWatch::of(VK_A));
    static WATCH_E: RefCell<KeyWatch> = RefCell::new(KeyWatch::of(VK_E));
}

pub(super) unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // The panel leaves the keyboard with the app in use, except for Escape, which closes it.
        if k.vkCode == VK_ESCAPE.0 as u32 {
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let plain =
                [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].iter().all(|v| GetAsyncKeyState(v.0 as i32) >= 0);
            if down && plain && OPEN.load(SeqCst) && !TYPING.load(SeqCst) && !ESCAPING.swap(true, SeqCst) {
                let _ = PostThreadMessageW(UI.load(SeqCst), WM_ESCAPE, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
            if ESCAPING.load(SeqCst) {
                ESCAPING.store(down, SeqCst);
                return LRESULT(1);
            }
        }
        let is_e = k.vkCode == VK_E.0 as u32;
        if (is_e || k.vkCode == VK_A.0 as u32) && k.dwExtraInfo != OURS {
            let held = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let win = held(VK_LWIN) || held(VK_RWIN);
            let other = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT);
            let manager = if is_e && down && win { crate::system::files::chosen() } else { None };
            let ready = if is_e { manager.is_some() } else { UI.load(SeqCst) != 0 };
            let act = if is_e { &WATCH_E } else { &WATCH }
                .with_borrow_mut(|w| w.key(k.vkCode as u16, down, win, other, ready));
            if act == Act::Open {
                // With the letter gone, Windows would see the Windows key pressed alone and open
                // Start. A key that means nothing, pressed in between, prevents that.
                send(&[(VIRTUAL_KEY(0xFF), false), (VIRTUAL_KEY(0xFF), true)], OURS);
                match manager {
                    Some(m) => crate::system::files::open(&m),
                    None => {
                        let _ = PostMessageW(Some(HWND(DOCK.load(SeqCst) as *mut _)), WM_WIN_A, WPARAM(0), LPARAM(0));
                    }
                }
            }
            if act != Act::Pass {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}
