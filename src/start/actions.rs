//! What a click leads to.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    App(String, bool),
    File(String),
    Open(String),
    Power(Power),
    Dock(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Out {
    Stay,
    Close,
    Run(Action),
    /// The menu of an app, at a point in the panel.
    Menu(String, (f32, f32)),
}

pub(super) fn power(p: Power) {
    use windows::Win32::System::Power::*;
    use windows::Win32::System::Shutdown::*;
    let shutdown = |args: &[&str]| {
        use std::os::windows::process::CommandExt;
        let exe = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into()))
            .join("System32\\shutdown.exe");
        let _ = std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).spawn();
        // no console window
    };
    match p {
        Power::Lock => {
            let _ = unsafe { LockWorkStation() };
        }
        Power::Sleep => {
            std::thread::spawn(|| unsafe {
                // Let the click or key that asked for it pass, or it wakes the PC again.
                std::thread::sleep(Duration::from_millis(700));
                let mut c = SYSTEM_POWER_CAPABILITIES::default();
                if GetPwrCapabilities(&mut c) && c.AoAc {
                    // Modern standby starts when the screen goes off.
                    let _ = SendNotifyMessageW(
                        HWND(DOCK.load(SeqCst) as *mut _),
                        WM_SYSCOMMAND,
                        WPARAM(SC_MONITORPOWER as usize),
                        LPARAM(2),
                    );
                } else {
                    let _ = SetSuspendState(false, false, false);
                }
            });
        }
        // Without /f, so apps can still ask about unsaved work.
        Power::SignOut => {
            let _ = unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED) };
        }
        Power::Restart => shutdown(&["/r", "/t", "0"]),
        Power::ShutDown => shutdown(&["/s", "/hybrid", "/t", "0"]),
    }
}

pub(super) fn perform(a: Action) {
    if cfg!(test) {
        return;
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match a {
        Action::App(id, admin) => {
            catalog::opened(&id);
            let target = format!("shell:AppsFolder\\{id}");
            if !admin {
                return crate::system::desktop::open(&target);
            }
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                ShellExecuteW(None, w!("runas"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
                CoUninitialize();
            });
        }
        Action::File(p) => catalog::show_file(&p),
        Action::Open(t) => crate::system::desktop::open(&t),
        Action::Power(p) => power(p),
        Action::Dock(t) => {
            TO_PIN.lock().unwrap().push(t);
            let _ = unsafe { PostMessageW(Some(HWND(DOCK.load(SeqCst) as *mut _)), WM_PIN, WPARAM(0), LPARAM(0)) };
        }
    }
}
