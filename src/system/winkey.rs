//! The Windows key: tapped alone it opens our Start menu, in any combination it stays Windows'.

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Recognises a lone tap. It never holds a key back, so none can get stuck.
#[derive(Default, Debug)]
pub struct WinWatch {
    held: Option<u16>,
    alone: bool,
}

pub fn is_win(vk: u16) -> bool {
    vk == VK_LWIN.0 || vk == VK_RWIN.0
}

impl WinWatch {
    /// True when this event completes a lone tap. `was_down`: the key was already down before it.
    /// `others`: Ctrl, Alt, Shift or the other Windows key is held.
    pub fn key(&mut self, vk: u16, down: bool, was_down: bool, others: bool) -> bool {
        if !is_win(vk) {
            self.alone &= !down;
            return false;
        }
        if down {
            // A release can go unseen, as when Win+L locks the screen, so what the keyboard
            // says decides whether this is a repeat or a new press.
            if self.held != Some(vk) || !was_down {
                (self.held, self.alone) = (Some(vk), !others);
            }
            return false;
        }
        let tap = self.held == Some(vk) && self.alone;
        if self.held == Some(vk) {
            (self.held, self.alone) = (None, false);
        }
        tap
    }
}

/// Marks keys sent from here, which are meant for Windows only.
const OURS: usize = 0x4D44_4B57;

static DOCK: AtomicIsize = AtomicIsize::new(0);
pub const WM_WIN_TAP: u32 = WM_APP + 5;

thread_local!(static WATCH: RefCell<WinWatch> = RefCell::new(WinWatch::default()));

fn send(keys: &[(VIRTUAL_KEY, bool)]) {
    let seq: Vec<INPUT> = keys
        .iter()
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: *vk,
                    dwFlags: if *up { KEYEVENTF_KEYUP } else { Default::default() },
                    dwExtraInfo: OURS,
                    ..Default::default()
                },
            },
        })
        .collect();
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

/// Windows' own Start menu, past our hook.
pub fn windows_start() {
    send(&[(VK_LWIN, false), (VK_LWIN, true)]);
}

unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != OURS {
            let vk = k.vkCode as u16;
            let held = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let others = is_win(vk)
                && (held(VK_CONTROL)
                    || held(VK_MENU)
                    || held(VK_SHIFT)
                    || held(if vk == VK_LWIN.0 { VK_RWIN } else { VK_LWIN }));
            let was_down = is_win(vk) && held(VIRTUAL_KEY(vk));
            // The borrow must end before anything is sent: that calls this hook again.
            let tap = WATCH.with_borrow_mut(|w| w.key(vk, down, was_down, others));
            if tap && crate::start::ready() {
                // Input sent from inside a hook goes in ahead of the event being handled. So
                // Windows sees a meaningless key before the release, and not a lone tap.
                send(&[(VIRTUAL_KEY(0xFF), false), (VIRTUAL_KEY(0xFF), true)]);
                let _ = PostMessageW(Some(HWND(DOCK.load(SeqCst) as *mut _)), WM_WIN_TAP, WPARAM(0), LPARAM(0));
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// `dock` is told about a tap with `WM_WIN_TAP`.
pub fn start(dock: isize) {
    DOCK.store(dock, SeqCst);
    // Keys wait for this thread's answer, so it does nothing else.
    std::thread::spawn(|| unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(inst.into()), 0).is_err() {
            return; // the key then simply stays with Windows
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const L: u16 = VK_LWIN.0;
    const R: u16 = VK_RWIN.0;

    /// Feeds events through a pretend keyboard and counts the taps.
    fn play(w: &mut WinWatch, events: &[(u16, bool)]) -> usize {
        let mut held: Vec<u16> = vec![];
        events
            .iter()
            .filter(|(vk, down)| {
                let was = held.contains(vk);
                let others =
                    held.iter().any(|h| h != vk && (is_win(*h) || [VK_CONTROL.0, VK_MENU.0, VK_SHIFT.0].contains(h)));
                let tap = w.key(*vk, *down, was, others);
                held.retain(|h| h != vk);
                if *down {
                    held.push(*vk);
                }
                tap
            })
            .count()
    }

    #[test]
    fn a_lone_tap_counts_once_even_when_held() {
        for k in [L, R] {
            assert_eq!(play(&mut WinWatch::default(), &[(k, true), (k, false)]), 1);
            assert_eq!(play(&mut WinWatch::default(), &[(k, true), (k, true), (k, true), (k, false)]), 1);
            assert_eq!(play(&mut WinWatch::default(), &[(k, true), (k, false), (k, true), (k, false)]), 2);
        }
    }

    #[test]
    fn combinations_never_count_in_any_release_order() {
        for k in [VK_E.0, VK_D.0, VK_L.0, VK_A.0, VK_1.0, VK_TAB.0, VK_LEFT.0] {
            assert_eq!(play(&mut WinWatch::default(), &[(L, true), (k, true), (k, false), (L, false)]), 0);
            assert_eq!(play(&mut WinWatch::default(), &[(L, true), (k, true), (L, false), (k, false)]), 0);
            assert_eq!(
                play(&mut WinWatch::default(), &[(L, true), (k, true), (k, false), (L, true), (L, false)]),
                0,
                "repeats after the combination"
            );
        }
        let s = VK_SHIFT.0;
        assert_eq!(
            play(
                &mut WinWatch::default(),
                &[(L, true), (s, true), (VK_S.0, true), (VK_S.0, false), (s, false), (L, false)]
            ),
            0
        );
        assert_eq!(
            play(
                &mut WinWatch::default(),
                &[(s, true), (L, true), (VK_S.0, true), (VK_S.0, false), (L, false), (s, false)]
            ),
            0
        );
        assert_eq!(
            play(&mut WinWatch::default(), &[(VK_CONTROL.0, true), (L, true), (L, false), (VK_CONTROL.0, false)]),
            0,
            "Ctrl+Win"
        );
        assert_eq!(
            play(&mut WinWatch::default(), &[(L, true), (R, true), (R, false), (L, false)]),
            0,
            "both Windows keys"
        );
    }

    #[test]
    fn a_tap_right_after_a_combination_counts() {
        assert_eq!(
            play(
                &mut WinWatch::default(),
                &[(L, true), (VK_E.0, true), (VK_E.0, false), (L, false), (L, true), (L, false)]
            ),
            1
        );
    }

    #[test]
    fn a_letter_still_held_from_typing_does_not_matter() {
        assert_eq!(play(&mut WinWatch::default(), &[(VK_T.0, true), (L, true), (VK_T.0, false), (L, false)]), 1);
    }

    /// Quick Settings takes the A of Win+A away and sends 0xFF instead.
    #[test]
    fn win_a_taken_by_quick_settings_is_no_tap() {
        assert_eq!(play(&mut WinWatch::default(), &[(L, true), (0xFF, true), (0xFF, false), (L, false)]), 0);
    }

    #[test]
    fn a_release_lost_to_the_lock_screen_is_forgotten() {
        let mut w = WinWatch::default();
        assert_eq!(play(&mut w, &[(L, true), (VK_L.0, true)]), 0); // locked: no releases seen
        assert_eq!(play(&mut w, &[(L, true), (L, false)]), 1);
        assert_eq!(play(&mut w, &[(L, false)]), 0, "a stray release");
    }
}
