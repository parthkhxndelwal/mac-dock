#![windows_subsystem = "windows"]
//! A macOS-style dock in place of the Windows taskbar.
//!
//! mac-dock.exe            run it (see guard.rs)
//! mac-dock.exe --quit     close a running dock and bring the taskbar back
//! mac-dock.exe --restore  just bring the taskbar back
//! mac-dock.exe --lid      play the lid's opening animation once

mod dock;
mod guard;
mod lid;
mod quick;
mod settings;
mod start;
mod system;
mod ui;

use start::catalog;
use system::taskbar;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn main() -> windows::core::Result<()> {
    unsafe {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let asked = |flag: &str| args.iter().any(|a| a == flag);
        if asked("--quit") || asked("--restore") {
            match FindWindowW(w!("MacDockWnd"), None) {
                Ok(h) if asked("--quit") => PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0))?,
                _ => taskbar::give_back(),
            }
            return Ok(());
        }
        if asked("--catalog") {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let done = catalog::help();
            // Nothing here needs tidying up, and some shell extensions are slow to leave.
            std::process::exit(done.is_err() as i32);
        }
        if asked("--lid") {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            return lid::preview(settings::number("lid", 0.0, 4000.0));
        }
        let _single = CreateMutexW(
            None,
            true,
            if asked("--dock") { w!("Local\\mac-dock") } else { w!("Local\\mac-dock-guard") },
        )?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        if !asked("--dock") {
            settings::ensure();
            guard::run();
            return Ok(());
        }
        dock::run()
    }
}
