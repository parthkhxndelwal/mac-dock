//! Which apps are pinned, which windows are open, and which belong together.

use std::collections::HashMap;
use std::path::PathBuf;
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub exe: String, // lower case
    pub aumid: String,
}

impl Identity {
    /// Store apps, installed web apps and Claude artifact apps share an exe with other
    /// apps, so only their app id tells them apart.
    fn id_only(&self) -> bool {
        self.aumid.contains('!') || self.aumid.contains("_crx_") || self.aumid.contains(".ArtifactApp.")
    }
    pub fn key(&self) -> String {
        if self.id_only() || self.exe.is_empty() {
            self.aumid.to_lowercase()
        } else {
            self.exe.clone()
        }
    }
    /// Does a window with identity `win` belong to this pin?
    pub fn owns(&self, win: &Identity) -> bool {
        if !self.aumid.is_empty() && self.aumid.eq_ignore_ascii_case(&win.aumid) {
            return true;
        }
        !self.id_only() && !win.id_only() && !self.exe.is_empty() && self.exe == win.exe
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub id: Identity,
    pub name: String,
    pub target: String,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub hwnd: isize,
    pub id: Identity,
}

pub unsafe fn take(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

unsafe fn store_aumid(s: &IPropertyStore) -> String {
    s.GetValue(&PKEY_AppUserModel_ID)
        .ok()
        .and_then(|v| PropVariantToStringAlloc(&v).ok())
        .map(|p| take(p))
        .unwrap_or_default()
}

fn stem(p: &str) -> String {
    PathBuf::from(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.into())
}

/// Describe something launchable: a .lnk, an .exe or `shell:AppsFolder\<id>`.
pub fn describe(target: &str) -> Option<App> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(target), None).ok()?;
        let lower = target.to_lowercase();
        if lower.starts_with("shell:appsfolder\\") {
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| take(p)).ok()?;
            return Some(App {
                id: Identity { exe: String::new(), aumid: target[17..].into() },
                name,
                target: target.into(),
            });
        }
        if lower.ends_with(".lnk") {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(target), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            let _ = link.GetPath(&mut buf, std::ptr::null_mut(), 0);
            let exe = HSTRING::from_wide(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)])
                .to_string_lossy()
                .to_lowercase();
            let aumid = link.cast::<IPropertyStore>().map(|s| store_aumid(&s)).unwrap_or_default();
            return Some(App { id: Identity { exe, aumid }, name: stem(target), target: target.into() });
        }
        let name = item.GetString(&PKEY_FileDescription).map(|p| take(p)).ok().filter(|s| !s.trim().is_empty());
        let name = if lower.ends_with("\\explorer.exe") {
            "File Explorer".into()
        } else {
            name.unwrap_or_else(|| stem(target))
        };
        Some(App { id: Identity { exe: lower, aumid: String::new() }, name, target: target.into() })
    }
}

fn pins_file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("mac-dock").join("pins.txt")
}

/// Pins live in %APPDATA%\mac-dock\pins.txt, one per line. The first run copies the taskbar's.
pub fn load_pins() -> Vec<App> {
    if let Ok(s) = std::fs::read_to_string(pins_file()) {
        return s.lines().map(str::trim).filter(|l| !l.is_empty()).filter_map(describe).collect();
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut targets = vec![format!("{windir}\\explorer.exe")];
    let dir = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut links: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
            .collect();
        links.sort();
        targets.extend(links.iter().map(|p| p.to_string_lossy().into_owned()));
    }
    let mut pins: Vec<App> = vec![];
    for p in targets.iter().filter_map(|t| describe(t)) {
        if !pins.iter().any(|q| q.id.key() == p.id.key()) {
            pins.push(p);
        }
    }
    save_pins(&pins);
    pins
}

pub fn save_pins(pins: &[App]) {
    let f = pins_file();
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let _ = std::fs::write(f, pins.iter().map(|p| p.target.clone() + "\n").collect::<String>());
}

pub fn class_name(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn title(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn alive(h: HWND) -> bool {
    unsafe { IsWindow(Some(h)).as_bool() }
}

/// Windows on other virtual desktops are cloaked, but so are the ghosts of suspended Store
/// apps. Only the former belong to a different desktop.
fn on_other_desktop(h: HWND) -> bool {
    thread_local! {
        // Never released: thread-locals die after COM does, and releasing then crashes.
        static MANAGER: std::mem::ManuallyDrop<Option<IVirtualDesktopManager>> =
            std::mem::ManuallyDrop::new(unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok());
    }
    MANAGER.with(|m| {
        m.as_ref().is_some_and(|m| unsafe { m.IsWindowOnCurrentVirtualDesktop(h) }.is_ok_and(|here| !here.as_bool()))
    })
}

pub fn is_cloaked(h: isize) -> bool {
    let mut c = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(HWND(h as *mut _), DWMWA_CLOAKED, &mut c as *mut _ as *mut _, 4) };
    c != 0
}

fn wants_button(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let forced = ex.contains(WS_EX_APPWINDOW);
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        if !forced && (owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE)) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        let shown = cloaked == 0 || (cloaked == DWM_CLOAKED_SHELL && on_other_desktop(h));
        shown
            && !matches!(class_name(h).as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow" | "Shell_TrayWnd")
    }
}

fn identify(h: HWND, pid: u32) -> Identity {
    unsafe {
        let mut id = Identity::default();
        if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            if QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                id.exe = String::from_utf16_lossy(&b[..n as usize]).to_lowercase();
            }
            let mut n = b.len() as u32;
            if GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))).is_ok() && n > 1 {
                id.aumid = String::from_utf16_lossy(&b[..n as usize - 1]);
            }
            let _ = CloseHandle(p);
        }
        // An id set on the window itself wins over the process's.
        if let Ok(s) = SHGetPropertyStoreForWindow::<IPropertyStore>(h) {
            let a = store_aumid(&s);
            if !a.is_empty() {
                id.aumid = a;
            }
        }
        id
    }
}

/// Remembers what each window is, so a refresh only inspects new ones.
#[derive(Default)]
pub struct Windows {
    known: HashMap<(isize, u32), Identity>,
}

impl Windows {
    pub fn identity(&self, h: isize) -> Option<Identity> {
        self.known.iter().find(|(k, _)| k.0 == h).map(|(_, v)| v.clone())
    }

    /// Open app windows, front to back, this desktop's before those on other desktops.
    pub fn list(&mut self) -> Vec<Window> {
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
            true.into()
        }
        let mut all: Vec<isize> = vec![];
        let _ = unsafe { EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize)) };
        let mut fresh = HashMap::new();
        let mut out = vec![];
        for raw in all {
            let h = HWND(raw as *mut _);
            if !wants_button(h) {
                continue;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            let id = self.known.remove(&(raw, pid)).unwrap_or_else(|| identify(h, pid));
            fresh.insert((raw, pid), id.clone());
            if !id.key().is_empty() {
                out.push(Window { hwnd: raw, id });
            }
        }
        self.known = fresh;
        out.sort_by_cached_key(|w| is_cloaked(w.hwnd));
        out
    }
}

/// What the taskbar's "End task" does: stop the program without asking it.
pub fn end_task(h: HWND) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != 0 {
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(p, 1);
                let _ = CloseHandle(p);
            }
        }
    }
}

/// The app behind a window that has no pin.
pub fn app_for(id: &Identity) -> App {
    let by_id = || describe(&format!("shell:AppsFolder\\{}", id.aumid));
    let found = if id.id_only() { by_id().or_else(|| describe(&id.exe)) } else { describe(&id.exe).or_else(by_id) };
    let mut a = found.unwrap_or(App { id: id.clone(), name: stem(&id.exe), target: id.exe.clone() });
    a.id = id.clone();
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(exe: &str, aumid: &str) -> Identity {
        Identity { exe: exe.into(), aumid: aumid.into() }
    }

    /// Prints what the dock sees: cargo test dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn dump() {
        unsafe extern "system" fn cb(h: HWND, _: LPARAM) -> BOOL {
            if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                let mut c = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut _, 4);
                let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
                println!(
                    "{:5} cloaked={c} owned={owned} iconic={} ex={:08x} {}",
                    wants_button(h),
                    IsIconic(h).as_bool(),
                    GetWindowLongPtrW(h, GWL_EXSTYLE),
                    class_name(h)
                );
            }
            true.into()
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = EnumWindows(Some(cb), LPARAM(0));
        }
        let mut w = Windows::default();
        for pass in 0..2 {
            let t = std::time::Instant::now();
            let l = w.list();
            println!("pass {pass}: {:?}", t.elapsed());
            if pass == 0 {
                l.iter().for_each(|w| println!("{:?} -> {}", w.id, app_for(&w.id).name));
            }
        }
    }

    #[test]
    fn web_apps_do_not_join_the_browser() {
        let chrome = id("c:\\chrome.exe", "Chrome");
        assert!(chrome.owns(&id("c:\\chrome.exe", "Chrome.UserData.Profile1")));
        assert!(!chrome.owns(&id("c:\\chrome.exe", "Chrome._crx_abc")));
    }

    #[test]
    fn artifact_apps_do_not_join_claude() {
        let artifact = id("c:\\claude-desktop.exe", "Anthropic.Claude.ArtifactApp.ff5b");
        let claude = id("c:\\claude-desktop.exe", "Claude_pzs8sxrjxfjjc!Claude");
        assert!(artifact.owns(&id("c:\\other.exe", "Anthropic.Claude.ArtifactApp.ff5b")));
        assert!(!artifact.owns(&claude));
        assert!(!claude.owns(&artifact));
        assert_ne!(artifact.key(), claude.key());
    }

    #[test]
    fn same_named_exes_in_different_folders_stay_apart() {
        assert!(!id("c:\\google\\chrome.exe", "Chrome").owns(&id("c:\\browserclaw\\chrome.exe", "BrowserClaw.X")));
    }
}
