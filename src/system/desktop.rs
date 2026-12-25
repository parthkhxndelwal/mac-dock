//! Small things asked of Windows: the clock, the battery, the screen, opening and pressing.

use super::apps;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const QUICK_SETTINGS: PCWSTR = w!("ControlCenterWindow");

pub fn reg_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut n),
        )
    };
    r.is_ok().then_some(v)
}

/// Settings > Accessibility > Text size. The panels grow as a whole, as far as the screen allows.
pub fn text_size() -> f32 {
    let percent = reg_dword(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor")).unwrap_or(100);
    (percent as f32 / 100.0).clamp(1.0, 1.3)
}

/// Settings > System > For developers > End task: adds it to taskbar menus, so to ours too.
pub fn end_task_enabled() -> bool {
    reg_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced\\TaskbarDeveloperSettings"),
        w!("TaskbarEndTask"),
    ) == Some(1)
}

pub fn press(keys: &[VIRTUAL_KEY]) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                ..Default::default()
            },
        },
    };
    let seq: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).chain(keys.iter().rev().map(|k| key(*k, true))).collect();
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

pub fn open(target: &str) {
    let t = HSTRING::from(target);
    // Some shell extensions block for seconds, so launch away from the UI thread.
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        ShellExecuteW(None, None, &t, None, None, SW_SHOWNORMAL);
        CoUninitialize();
    });
}

/// Put Quick Settings centred on `x` with its bottom edge at `bottom`. Windows always opens it in
/// the screen's corner, so catch the window as it opens and move it.
pub fn place_quick_settings(x: i32, bottom: i32, monitor: RECT, scale: f32) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let started = Instant::now();
        // Windows places it more than once while opening, so keep correcting for a moment.
        while started.elapsed() < Duration::from_millis(600) {
            unsafe {
                if let Ok(h) = FindWindowExW(None, None, QUICK_SETTINGS, None) {
                    let mut r = RECT::default();
                    if IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() {
                        let w = r.right - r.left;
                        let left = (x - w / 2).clamp(monitor.left, (monitor.right - w).max(monitor.left));
                        // The window has a 12 dip transparent border around the visible panel.
                        let top = bottom + (12.0 * scale) as i32 - (r.bottom - r.top);
                        if (r.left, r.top) != (left, top) {
                            let _ = SetWindowPos(h, None, left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        BUSY.store(false, Ordering::SeqCst);
    });
}

pub fn activate(raw: isize) {
    unsafe {
        let h = hwnd(raw);
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn local_clock() -> (String, String) {
    let t = unsafe { GetLocalTime() };
    const D: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // 12 or 24 hours, as set in Windows.
    let mut b = [0u16; 64];
    let n = unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, Some(&t), None, Some(&mut b)) };
    let time =
        if n > 1 { String::from_utf16_lossy(&b[..n as usize - 1]) } else { format!("{:02}:{:02}", t.wHour, t.wMinute) };
    (time, format!("{} {} {}", D[t.wDayOfWeek as usize % 7], t.wDay, M[(t.wMonth as usize + 11) % 12]))
}

pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    (s.BatteryLifePercent <= 100 && s.BatteryFlag & 128 == 0).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

/// Is the foreground window a game, video or presentation covering the whole monitor?
pub fn fullscreen(mon: &RECT) -> bool {
    unsafe {
        let h = GetForegroundWindow();
        let mut r = RECT::default();
        if h.is_invalid() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        // Maximised windows cover the monitor too, but they keep their frame.
        let style = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32);
        if style.contains(WS_CAPTION) || style.contains(WS_THICKFRAME) {
            return false;
        }
        r.left <= mon.left
            && r.top <= mon.top
            && r.right >= mon.right
            && r.bottom >= mon.bottom
            && !matches!(
                apps::class_name(h).as_str(),
                "Progman"
                    | "WorkerW"
                    | "Windows.UI.Core.CoreWindow"
                    | "XamlExplorerHostIslandWindow"
                    | "ForegroundStaging"
                    | "MultitaskingViewFrame"
            )
    }
}

pub fn metrics() -> (RECT, f32) {
    unsafe {
        let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcMonitor, dx as f32 / 96.0)
    }
}

/// Hand back memory that starting up or a passing visitor needed. Freed pieces stay with a
/// program's heaps until it asks for this.
pub fn tidy(first: bool) {
    unsafe {
        let ask = [1u32, 0]; // HEAP_OPTIMIZE_RESOURCES_INFORMATION: version, flags
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(&ask as *const _ as *const _), size_of_val(&ask));
        let mut heaps = [HANDLE::default(); 64];
        let n = GetProcessHeaps(&mut heaps) as usize;
        for h in &heaps[..n.min(64)] {
            HeapCompact(*h, HEAP_FLAGS(0));
        }
        if first {
            // Much of a program is only needed to start it. Windows may have those pages back; any
            // that are wanted after all return by themselves.
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}
