//! The icons other apps keep in the notification area, for a list of the dock's own.
//!
//! Windows remembers every icon it has seen in the registry, in the order it shows them, and answers
//! whether one is there now. That gives each icon's owner and picture. UI Automation gives the text it
//! has at the moment; that works while the taskbar is hidden, and opens nothing.
//!
//! A click is the message Explorer would send to the icon's owner. The number of that message is only
//! known to Explorer, so it is read (never written) from Explorer's memory. UI Automation could click
//! too, but puts the keyboard into Explorer's hidden window and gives apps a place off the screen for
//! their menu. It is only used when the message cannot be found, for example after a Windows update
//! has moved things around.

use crate::system::controls::{Read, State};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{w, Error, Interface, Result, BOOL, BSTR, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Square, premultiplied BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: usize,
    pub px: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrayIcon {
    /// The same for as long as the icon is there.
    pub id: String,
    pub name: String,
    pub picture: Option<Picture>,
    pub exe: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Click {
    Left,
    Right,
}

/// What the panel asks of the icons.
pub enum Tray {
    List,
    Press(String),
    Menu(String, (i32, i32)),
}

/// Runs until the panel is gone, and still does what was asked last.
pub fn worker(asked: Receiver<Tray>, icon_px: usize, update: impl Fn(&mut dyn FnMut(&mut State))) {
    for t in asked {
        // An app that is gone or does not listen has nothing to show for it either way.
        let _ = match t {
            Tray::List => {
                let icons = Read::from(list(icon_px).ok().map(Arc::new));
                update(&mut |s| s.tray = icons.clone());
                Ok(())
            }
            Tray::Press(id) => press(&id),
            Tray::Menu(id, near) => menu(&id, near),
        };
    }
}

/// All icons, those on the taskbar first. Blocks for a moment: not for a window's own thread.
pub fn list(size: usize) -> Result<Vec<TrayIcon>> {
    let _com = Com::new();
    let found = look()?;
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let icons = found
        .iter()
        .map(|f| {
            let owner = f.owner.as_ref();
            let exe = owner.map(|o| o.path.clone());
            let picture = owner
                .and_then(|o| value(&format!("{ROOT}\\{}", o.key), "IconSnapshot"))
                .and_then(|png| from_png(&wic, &png, size))
                .or_else(|| from_exe(&wic, exe.as_deref()?, size));
            TrayIcon { id: f.id.clone(), name: f.name.clone(), picture, exe }
        })
        .collect();
    // Finding the messages takes longer. Have them ready by the time something is clicked.
    let owners: Vec<Owner> = found.into_iter().filter_map(|f| f.owner).collect();
    std::thread::spawn(move || {
        let mut known = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
        if owners.iter().any(|o| !known.contains_key(&o.id())) {
            let _ = search(&owners, &mut known);
            // Not found counts as known too: a list opened again should not search again.
            for o in &owners {
                known.entry(o.id()).or_insert(0);
            }
        }
    });
    Ok(icons)
}

/// Do what a left click on the icon does.
pub fn press(id: &str) -> Result<()> {
    click(id, Click::Left, None)
}

/// Do what a right click on the icon does. `near` is in real screen pixels. Apps that do not ask
/// Windows for the place open their menu at the mouse pointer instead.
pub fn menu(id: &str, near: (i32, i32)) -> Result<()> {
    click(id, Click::Right, Some(near))
}

fn click(id: &str, what: Click, near: Option<(i32, i32)>) -> Result<()> {
    let _com = Com::new();
    let found = look()?;
    let f = found.iter().find(|f| f.id == id).ok_or_else(|| Error::from(ERROR_NOT_FOUND))?;
    let at = near.unwrap_or_else(|| {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    });
    if let Some(r) = f.owner.as_ref().and_then(record) {
        if send(&r, what, at).is_ok() {
            return Ok(());
        }
    }
    by_automation(f.element.as_ref().ok_or_else(|| Error::from(ERROR_NOT_SUPPORTED))?, what)
}

// ---- Who has an icon ----

const ROOT: &str = "Control Panel\\NotifyIconSettings";

#[derive(Clone, Debug)]
struct Owner {
    /// Its key in the registry.
    key: String,
    /// Zero for an icon known by its guid.
    window: isize,
    uid: u32,
    guid: Option<GUID>,
    path: String,
    /// Its text when Windows first saw it.
    tip: String,
    /// On the taskbar itself, not behind the arrow.
    promoted: bool,
}

impl Owner {
    fn id(&self) -> String {
        format!("{}-{:x}", self.key, self.window)
    }
}

struct Found {
    id: String,
    name: String,
    owner: Option<Owner>,
    element: Option<IUIAutomationElement>,
}

fn look() -> Result<Vec<Found>> {
    let owners = living();
    let u: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
    let mut bar = shown(&u, w!("Shell_TrayWnd"));
    let over = shown(&u, w!("TopLevelWindowForOverflowXamlIsland"));
    // The registry can say "on the taskbar" for an icon that is not there yet.
    if owners.iter().filter(|o| o.promoted).count() == bar.len() {
        let (on, behind): (Vec<_>, Vec<_>) = owners.into_iter().partition(|o| o.promoted);
        let mut all = join(on, bar, true);
        all.extend(join(behind, over, true));
        return Ok(all);
    }
    let ordered = bar.is_empty();
    bar.extend(over);
    Ok(join(owners, bar, ordered))
}

/// Put owners and what is shown together. `ordered`: both are in the same order.
fn join(owners: Vec<Owner>, shown: Vec<(String, IUIAutomationElement)>, ordered: bool) -> Vec<Found> {
    let hints: Vec<(String, String)> = owners.iter().map(|o| (o.tip.clone(), stem(&o.path))).collect();
    let names: Vec<&str> = shown.iter().map(|s| s.0.as_str()).collect();
    let pairs = align(&hints, &names, ordered);
    let more = names.len().saturating_sub(owners.len());
    let mut elements: Vec<Option<(String, IUIAutomationElement)>> = shown.into_iter().map(Some).collect();
    let mut out = vec![];
    for (owner, pair) in owners.into_iter().zip(&pairs) {
        let seen = pair.and_then(|(n, sure)| elements[n].take().filter(|_| sure));
        let (text, element) = seen.map_or((None, None), |(t, e)| (Some(t), Some(e)));
        let name = text
            .and_then(|t| one_line(current(&t, &owner.tip)))
            .or_else(|| one_line(&owner.tip))
            .unwrap_or_else(|| app_name(&owner.path));
        out.push(Found { id: owner.id(), name, owner: Some(owner), element });
    }
    // Shown, but Windows has nothing on it: only UI Automation can click these.
    for (name, e) in elements.into_iter().flatten().take(more) {
        if let (Some(name), Some(id)) = (one_line(&name), runtime_id(&e)) {
            out.push(Found { id, name, owner: None, element: Some(e) });
        }
    }
    out
}

/// For each owner, the shown icon it goes with, and whether that is certain. In the same
/// order, and with as many of one as of the other, there is nothing to guess. Otherwise names decide.
fn align(owners: &[(String, String)], names: &[&str], ordered: bool) -> Vec<Option<(usize, bool)>> {
    let (n, m) = (owners.len(), names.len());
    let mut best = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let both = best[i + 1][j + 1] + likeness(&owners[i], names[j]);
            best[i][j] = both.max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let (mut out, mut i, mut j) = (vec![None; n], 0, 0);
    while i < n && j < m {
        let like = likeness(&owners[i], names[j]);
        if best[i][j] == best[i + 1][j + 1] + like {
            out[i] = Some((j, (ordered && n == m) || like > 1));
            (i, j) = (i + 1, j + 1);
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn likeness((tip, exe): &(String, String), name: &str) -> u32 {
    let (tip, exe, name) = (tip.to_lowercase(), exe.to_lowercase(), name.to_lowercase());
    let first = |s: &str| s.split_whitespace().next().unwrap_or_default().to_string();
    if !tip.is_empty() && tip == name {
        20
    } else if (exe.len() > 2 && name.contains(&exe)) || (first(&tip).len() > 2 && first(&tip) == first(&name)) {
        8
    } else {
        1
    }
}

/// Everything in the registry that has an icon right now, in the order Windows shows them.
fn living() -> Vec<Owner> {
    let mut keys: Vec<String> = value(ROOT, "UIOrderList")
        .unwrap_or_default()
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()).to_string())
        .collect();
    let listed: HashSet<String> = keys.iter().cloned().collect();
    keys.extend(subkeys(ROOT).into_iter().filter(|k| !listed.contains(k)));
    let running = Running::now();
    let mut out = vec![];
    for k in keys {
        let key = format!("{ROOT}\\{k}");
        let Some(path) = text(&key, "ExecutablePath").map(|p| real_path(&p)) else { continue };
        let guid = text(&key, "IconGuid").and_then(|g| parse_guid(&g));
        let uid = number(&key, "UID").unwrap_or(0);
        let windows = if guid.is_some() { vec![0] } else { running.windows(&path) };
        for window in windows {
            if there(window, uid, guid) {
                out.push(Owner {
                    key: k.clone(),
                    window,
                    uid,
                    guid,
                    path: path.clone(),
                    tip: text(&key, "InitialTooltip").unwrap_or_default(),
                    promoted: number(&key, "IsPromoted") == Some(1),
                });
            }
        }
    }
    out
}

fn there(window: isize, uid: u32, guid: Option<GUID>) -> bool {
    let i = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: HWND(window as *mut _),
        uID: uid,
        guidItem: guid.unwrap_or_default(),
    };
    unsafe { Shell_NotifyIconGetRect(&i) }.is_ok()
}

/// All windows, by the program they belong to.
#[derive(Default)]
struct Running {
    by_path: HashMap<String, Vec<isize>>,
    /// Programs that do not let their path be read are known by file name alone.
    by_name: HashMap<String, Vec<isize>>,
}

impl Running {
    fn now() -> Running {
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
            (*(l.0 as *mut Vec<HWND>)).push(h);
            true.into()
        }
        let (mut windows, mut out) = (Vec::<HWND>::new(), Running::default());
        unsafe {
            let _ = EnumWindows(Some(add), LPARAM(&mut windows as *mut _ as isize));
            // Windows that only take messages are not in there, and some icons belong to one.
            let mut last = None;
            while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), last, None, None) {
                windows.push(h);
                last = Some(h);
            }
        }
        let names = process_names();
        let mut paths: HashMap<u32, Option<String>> = HashMap::new();
        for h in windows {
            let mut process = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut process)) };
            let path = paths.entry(process).or_insert_with(|| process_path(process));
            if let Some(p) = path {
                out.by_path.entry(p.to_lowercase()).or_default().push(h.0 as isize);
            } else if let Some(n) = names.get(&process) {
                out.by_name.entry(n.to_lowercase()).or_default().push(h.0 as isize);
            }
        }
        out
    }

    fn windows(&self, path: &str) -> Vec<isize> {
        let path = path.to_lowercase();
        let name = path.rsplit('\\').next().unwrap_or_default();
        self.by_path.get(&path).or_else(|| self.by_name.get(name)).cloned().unwrap_or_default()
    }
}

fn process_path(process: u32) -> Option<String> {
    unsafe {
        let p = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?);
        let (mut b, mut n) = ([0u16; 1024], 1024);
        QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
}

fn process_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(all.0, &mut e);
        while more.is_ok() {
            out.insert(e.th32ProcessID, until_nul(&e.szExeFile));
            more = Process32NextW(all.0, &mut e);
        }
    }
    out
}

// ---- What is shown ----

fn shown(u: &IUIAutomation, class: PCWSTR) -> Vec<(String, IUIAutomationElement)> {
    let ask = || unsafe {
        // The hidden top window says it is empty. The one inside it does not.
        let top = FindWindowW(class, None)?;
        let inner = FindWindowExW(Some(top), None, w!("Windows.UI.Composition.DesktopWindowContentBridge"), None)?;
        // Windows' own items (network, clock, the arrow) go by another id.
        let is = u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from("NotifyItemIcon")))?;
        let l = u.ElementFromHandle(inner)?.FindAll(TreeScope_Descendants, &is)?;
        (0..l.Length()?)
            .map(|i| l.GetElement(i).and_then(|e| Ok((e.CurrentName()?.to_string(), e))))
            .collect::<Result<Vec<_>>>()
    };
    ask().unwrap_or_default()
}

fn runtime_id(e: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let a = e.GetRuntimeId().ok()?;
        let n = (*a).rgsabound[0].cElements as usize;
        let ids = std::slice::from_raw_parts((*a).pvData as *const i32, n).to_vec();
        let _ = windows::Win32::System::Ole::SafeArrayDestroy(a);
        Some(ids.iter().map(|i| format!("{i:x}")).collect::<Vec<_>>().join("."))
    }
}

fn by_automation(e: &IUIAutomationElement, what: Click) -> Result<()> {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let before = GetForegroundWindow();
        match what {
            Click::Left => e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?,
            Click::Right => e.cast::<IUIAutomationElement3>()?.ShowContextMenu()?,
        }
        // The keyboard now belongs to Explorer's hidden window. Unless the app comes forward to take
        // it, give it back, or typing goes nowhere.
        let stuck = || {
            let f = GetForegroundWindow();
            !f.is_invalid() && f != before && !IsWindowVisible(f).as_bool()
        };
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(30));
            if !stuck() {
                return Ok(());
            }
        }
        if IsWindowVisible(before).as_bool() {
            // Windows refuses SetForegroundWindow here, but lets this through.
            let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let _ = u.ElementFromHandle(before).and_then(|e| e.SetFocus());
        }
        Ok(())
    }
}

// ---- The message ----

/// What Explorer notes down for each icon, as far as it matters here.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    window: isize,
    uid: u32,
    guid: GUID,
    version: u32,
    message: u32,
}

/// Where in Explorer's memory each record is, by the icon's id.
static RECORDS: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

const RECORD: usize = 76;

/// Nothing unless every part of it makes sense: sending a wrong message is worse than sending none.
fn parse(b: &[u8]) -> Option<Record> {
    let four = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let window = u64::from_le_bytes(b.get(..8)?.try_into().ok()?);
    let guid = GUID {
        data1: four(12)?,
        data2: four(16)? as u16,
        data3: (four(16)? >> 16) as u16,
        data4: b.get(20..28)?.try_into().ok()?,
    };
    let r = Record { window: window as isize, uid: four(8)?, guid, version: four(68)?, message: four(72)? };
    let sound = window != 0
        && window <= u32::MAX as u64
        && matches!(r.version, 0 | 3 | 4)
        && (WM_USER..=0xffff).contains(&r.message);
    sound.then_some(r)
}

fn belongs(r: &Record, o: &Owner) -> bool {
    match o.guid {
        Some(g) => r.guid == g,
        None => r.window == o.window && r.uid == o.uid && r.guid == GUID::zeroed(),
    }
}

/// The icon's record. Its place is only trusted if the record is still there.
fn record(o: &Owner) -> Option<Record> {
    let mut known = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    let at = |known: &BTreeMap<String, usize>| {
        let (explorer, mut b) = (explorer().ok()?, [0u8; RECORD]);
        let place = known.get(&o.id()).copied().filter(|p| *p != 0)?;
        (read(&explorer, place, &mut b) == RECORD).then(|| parse(&b)).flatten().filter(|r| belongs(r, o))
    };
    at(&known).or_else(|| {
        search(std::slice::from_ref(o), &mut known).ok()?;
        at(&known)
    })
}

fn explorer() -> Result<Handle> {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(FindWindowW(w!("Shell_TrayWnd"), None)?, Some(&mut process));
        OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, false, process).map(Handle)
    }
}

fn read(explorer: &Handle, at: usize, into: &mut [u8]) -> usize {
    let mut got = 0;
    let to = into.as_mut_ptr() as *mut c_void;
    match unsafe { ReadProcessMemory(explorer.0, at as *const _, to, into.len(), Some(&mut got)) } {
        Ok(()) => got,
        Err(_) => 0,
    }
}

/// Go through Explorer's memory until each of these has been found.
fn search(owners: &[Owner], known: &mut BTreeMap<String, usize>) -> Result<()> {
    const PIECE: usize = 1 << 20;
    let explorer = explorer()?;
    let mut left: Vec<&Owner> = owners.iter().collect();
    let windows: HashSet<u64> = owners.iter().map(|o| o.window as u64).collect();
    let guids = owners.iter().any(|o| o.guid.is_some());
    let (mut b, mut at) = (vec![0u8; PIECE + RECORD], 0usize);
    let mut m = MEMORY_BASIC_INFORMATION::default();
    let whole = size_of::<MEMORY_BASIC_INFORMATION>();
    while !left.is_empty() && unsafe { VirtualQueryEx(explorer.0, Some(at as *const _), &mut m, whole) } != 0 {
        let (start, end) = (m.BaseAddress as usize, m.BaseAddress as usize + m.RegionSize);
        at = end;
        if m.State != MEM_COMMIT || m.Type != MEM_PRIVATE || m.Protect != PAGE_READWRITE {
            continue;
        }
        for piece in (start..end).step_by(PIECE) {
            let n = (end - piece).min(b.len()); // a little into the next, for a record across the edge
            let got = read(&explorer, piece, &mut b[..n]);
            for o in (0..got.saturating_sub(RECORD - 1)).step_by(8) {
                let first = u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
                if first == 0 || first > u32::MAX as u64 || !(guids || windows.contains(&first)) {
                    continue;
                }
                let Some(r) = parse(&b[o..o + RECORD]) else { continue };
                left.retain(|w| {
                    let hit = belongs(&r, w);
                    if hit {
                        known.insert(w.id(), piece + o);
                    }
                    !hit
                });
            }
            if left.is_empty() {
                break;
            }
        }
    }
    Ok(())
}

/// What Explorer sends for a click, by the version of the rules the app asked for.
fn messages(r: &Record, what: Click, (x, y): (i32, i32)) -> Vec<(usize, isize)> {
    let mut events = match what {
        Click::Left => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        Click::Right => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
    };
    if r.version >= 3 {
        events.push(if what == Click::Left { NIN_SELECT } else { WM_CONTEXTMENU });
    }
    let place = (x as u16 as usize) | (y as u16 as usize) << 16;
    let pack = |e: u32| match r.version {
        4 => (place, (e | r.uid << 16) as isize),
        _ => (r.uid as usize, e as isize),
    };
    events.into_iter().map(pack).collect()
}

fn send(r: &Record, what: Click, at: (i32, i32)) -> Result<()> {
    unsafe {
        let window = HWND(r.window as *mut _);
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        // Without this its window stays behind the others, and its menu does not close by itself.
        let _ = AllowSetForegroundWindow(process);
        for (w, l) in messages(r, what, at) {
            PostMessageW(Some(window), r.message, WPARAM(w), LPARAM(l))?;
        }
    }
    Ok(())
}

// ---- Pictures ----

fn from_png(wic: &IWICImagingFactory, png: &[u8], size: usize) -> Option<Picture> {
    unsafe {
        let s = wic.CreateStream().ok()?;
        s.InitializeFromMemory(png).ok()?;
        let d = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        fit(wic, &d.GetFrame(0).ok()?.cast().ok()?, size)
    }
}

fn from_exe(wic: &IWICImagingFactory, path: &str, size: usize) -> Option<Picture> {
    let mut name = [0u16; 260];
    let wide: Vec<u16> = path.encode_utf16().collect();
    name.get_mut(..wide.len())?.copy_from_slice(&wide);
    unsafe {
        let mut icon = [HICON::default()];
        let n = PrivateExtractIconsW(&name, 0, size as i32, size as i32, Some(&mut icon), None, 0);
        if n == 0 || n == u32::MAX || icon[0].is_invalid() {
            return None;
        }
        let p = wic.CreateBitmapFromHICON(icon[0]).ok().and_then(|b| fit(wic, &b.cast().ok()?, size));
        let _ = DestroyIcon(icon[0]);
        p
    }
}

/// Scale to a square of `size`, keeping its shape.
fn fit(wic: &IWICImagingFactory, from: &IWICBitmapSource, size: usize) -> Option<Picture> {
    unsafe {
        let (mut w, mut h) = (0, 0);
        from.GetSize(&mut w, &mut h).ok()?;
        let (x, y, w, h) = inside(w as usize, h as usize, size)?;
        // Premultiplied before scaling, so that see-through pixels do not darken the edges.
        let c = wic.CreateFormatConverter().ok()?;
        let to = &GUID_WICPixelFormat32bppPBGRA;
        c.Initialize(from, to, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let s = wic.CreateBitmapScaler().ok()?;
        s.Initialize(&c, w as u32, h as u32, WICBitmapInterpolationModeFant).ok()?;
        let mut small = vec![0u8; w * h * 4];
        s.CopyPixels(std::ptr::null(), (w * 4) as u32, &mut small).ok()?;
        if small.chunks_exact(4).all(|p| p[3] == 0) {
            return None;
        }
        let mut px = vec![0u8; size * size * 4];
        for (row, line) in small.chunks_exact(w * 4).enumerate() {
            let at = ((y + row) * size + x) * 4;
            px[at..at + w * 4].copy_from_slice(line);
        }
        Some(Picture { size, px })
    }
}

/// Left, top, width and height of a `w` by `h` picture in a square.
fn inside(w: usize, h: usize, size: usize) -> Option<(usize, usize, usize, usize)> {
    let long = w.max(h);
    if w == 0 || h == 0 || size == 0 {
        return None;
    }
    let (w, h) = ((w * size / long).max(1), (h * size / long).max(1));
    Some(((size - w) / 2, (size - h) / 2, w, h))
}

// ---- Names and the registry ----

/// The first line that says something. Later lines are details, often changing ones.
fn one_line(t: &str) -> Option<String> {
    t.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).find(|l| !l.is_empty())
}

/// Once an app has changed its text, Windows reads out the one it started with and then the present
/// one. `first` is what it started with long ago, so also look for its first word coming again.
fn current<'a>(shown: &'a str, first: &str) -> &'a str {
    if let Some(rest) = shown.strip_prefix(first).and_then(|r| r.strip_prefix(' ')) {
        if !first.is_empty() && !rest.trim().is_empty() {
            return rest;
        }
    }
    let word = shown.split_whitespace().next().unwrap_or_default();
    let again = shown.match_indices(word).skip(1).find(|(at, _)| {
        let (before, after) = (&shown[..*at], &shown[at + word.len()..]);
        before.ends_with(' ') && !after.starts_with(char::is_alphanumeric)
    });
    match again {
        Some((at, _)) if word.len() > 2 => &shown[at..],
        _ => shown,
    }
}

/// File name without folder and ending.
fn stem(path: &str) -> String {
    let name = path.rsplit('\\').next().unwrap_or_default();
    name.rsplit_once('.').map_or(name, |n| n.0).to_string()
}

/// What the program calls itself, or its file name.
fn app_name(path: &str) -> String {
    let ask = || unsafe {
        let p = HSTRING::from(path);
        let mut b = vec![0u8; GetFileVersionInfoSizeW(&p, None) as usize];
        if b.is_empty() {
            return None;
        }
        GetFileVersionInfoW(&p, None, b.len() as u32, b.as_mut_ptr() as *mut _).ok()?;
        let find = |what: &str| {
            let (mut at, mut n) = (std::ptr::null_mut::<c_void>(), 0);
            let ok = VerQueryValueW(b.as_ptr() as *const _, &HSTRING::from(what), &mut at, &mut n).as_bool();
            (ok && n > 0 && !at.is_null()).then_some((at, n as usize))
        };
        let (lang, n) = find("\\VarFileInfo\\Translation")?;
        if n < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(lang as *const u16, 2);
        let (t, n) = find(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]))?;
        one_line(&until_nul(std::slice::from_raw_parts(t as *const u16, n)))
    };
    ask().unwrap_or_else(|| stem(path))
}

fn until_nul(t: &[u16]) -> String {
    String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())])
}

fn parse_guid(t: &str) -> Option<GUID> {
    let hex: String = t.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok()).flatten().map(GUID::from_u128)
}

/// Windows writes well-known folders as `{guid}\rest`.
fn real_path(path: &str) -> String {
    let ask = || unsafe {
        let (folder, rest) = path.strip_prefix('{')?.split_once('}')?;
        let p = SHGetKnownFolderPath(&parse_guid(folder)?, KF_FLAG_DEFAULT, None).ok()?;
        let t = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        Some(t? + rest)
    };
    ask().unwrap_or_else(|| path.to_string())
}

fn value(key: &str, name: &str) -> Option<Vec<u8>> {
    let (key, name, mut n) = (HSTRING::from(key), HSTRING::from(name), 0);
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_ANY, None, None, Some(&mut n)).ok().ok()?;
        let mut b = vec![0u8; n as usize];
        let to = Some(b.as_mut_ptr() as *mut c_void);
        RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_ANY, None, to, Some(&mut n)).ok().ok()?;
        b.truncate(n as usize);
        Some(b)
    }
}

fn text(key: &str, name: &str) -> Option<String> {
    let b = value(key, name)?;
    Some(until_nul(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
}

fn number(key: &str, name: &str) -> Option<u32> {
    Some(u32::from_le_bytes(value(key, name)?.get(..4)?.try_into().ok()?))
}

fn subkeys(key: &str) -> Vec<String> {
    let (mut out, mut k) = (vec![], HKEY::default());
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut k).is_err() {
            return out;
        }
        loop {
            let (mut b, mut n) = ([0u16; 256], 256);
            let to = Some(PWSTR(b.as_mut_ptr()));
            if RegEnumKeyExW(k, out.len() as u32, to, &mut n, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = RegCloseKey(k);
    }
    out
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Com(bool);

impl Com {
    fn new() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners(l: &[(&str, &str)]) -> Vec<(String, String)> {
        l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn bytes(r: &Record) -> Vec<u8> {
        let mut b = vec![0u8; RECORD];
        b[..8].copy_from_slice(&(r.window as u64).to_le_bytes());
        b[8..12].copy_from_slice(&r.uid.to_le_bytes());
        b[12..16].copy_from_slice(&r.guid.data1.to_le_bytes());
        b[16..18].copy_from_slice(&r.guid.data2.to_le_bytes());
        b[18..20].copy_from_slice(&r.guid.data3.to_le_bytes());
        b[20..28].copy_from_slice(&r.guid.data4);
        b[68..72].copy_from_slice(&r.version.to_le_bytes());
        b[72..76].copy_from_slice(&r.message.to_le_bytes());
        b
    }

    fn icon(version: u32) -> Record {
        Record { window: 0x1234, uid: 7, guid: GUID::zeroed(), version, message: 0x8007 }
    }

    #[test]
    fn as_many_owners_as_names_go_together_in_order() {
        let pairs = align(&owners(&[("", "aaa"), ("", "bbb")]), &["One", "Two"], true);
        assert_eq!(pairs, [Some((0, true)), Some((1, true))]);
        let unsure = align(&owners(&[("", "aaa")]), &["One"], false);
        assert_eq!(unsure, [Some((0, false))]);
    }

    #[test]
    fn names_decide_when_one_is_missing() {
        let pairs = align(&owners(&[("", "alpha"), ("", "beta"), ("Gamma 1", "g")]), &["Beta: idle", "Gamma 2"], true);
        assert_eq!(pairs, [None, Some((0, true)), Some((1, true))]);
        // With nothing to go by, the pair is a guess and says so.
        assert_eq!(align(&owners(&[("", "alpha")]), &["x", "y"], true)[0].map(|p| p.1), Some(false));
        assert_eq!(align(&owners(&[("", "alpha")]), &[], true), [None]);
    }

    #[test]
    fn records_are_read_back_and_checked() {
        let guid = GUID::from_u128(0x7a1c6b52_0f0e_4b55_9d0c_5d1f3a2b9c01);
        for r in [icon(0), icon(3), icon(4), Record { guid, ..icon(4) }] {
            assert_eq!(parse(&bytes(&r)), Some(r));
        }
        for r in [icon(2), Record { message: 0x10, ..icon(0) }, Record { window: 0, ..icon(0) }] {
            assert_eq!(parse(&bytes(&r)), None);
        }
        assert_eq!(parse(&[0; 40]), None);
    }

    #[test]
    fn clicks_follow_the_version_the_app_asked_for() {
        assert_eq!(messages(&icon(0), Click::Left, (5, 6)), [(7, 0x201), (7, 0x202)]);
        assert_eq!(messages(&icon(3), Click::Right, (5, 6)), [(7, 0x204), (7, 0x205), (7, 0x7b)]);
        let at = 0x0006_fffb; // x = -5, y = 6
        assert_eq!(messages(&icon(4), Click::Left, (-5, 6)), [(at, 0x7_0201), (at, 0x7_0202), (at, 0x7_0400)]);
    }

    #[test]
    fn names_are_one_line() {
        assert_eq!(one_line("\r\n  App \t name\nSyncing"), Some("App name".into()));
        assert_eq!(one_line(" \n"), None);
        assert_eq!(current("App App: busy", "App"), "App: busy");
        assert_eq!(current("App 1 App 2", "Old"), "App 2");
        assert_eq!(current("App Apps", "Old"), "App Apps");
        assert_eq!((current("App", "App"), current("App", ""), current("Other", "App")), ("App", "App", "Other"));
        assert_eq!(stem(r"C:\a.b\Tool.App.exe"), "Tool.App");
    }

    #[test]
    fn pictures_keep_their_shape() {
        assert_eq!(inside(32, 32, 40), Some((0, 0, 40, 40)));
        assert_eq!(inside(32, 16, 40), Some((0, 10, 40, 20)));
        assert_eq!(inside(0, 16, 40), None);
    }

    #[test]
    fn guids_and_folders() {
        let g = GUID::from_u128(0x7a1c6b52_0f0e_4b55_9d0c_5d1f3a2b9c01);
        assert_eq!(parse_guid("{7A1C6B52-0F0E-4B55-9D0C-5D1F3A2B9C01}"), Some(g));
        assert_eq!(parse_guid("{7A1C}"), None);
        assert_eq!(real_path(r"C:\x.exe"), r"C:\x.exe");
        assert!(real_path(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\x.exe").to_lowercase().ends_with(r"system32\x.exe"));
    }

    /// Looks at the real icons and clicks nothing. Run it after a Windows update:
    /// `cargo test tray -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn every_icon_has_a_record() {
        let _com = Com::new();
        let owners: Vec<Owner> = look().unwrap().into_iter().filter_map(|f| f.owner).collect();
        let (mut known, start) = (BTreeMap::new(), std::time::Instant::now());
        search(&owners, &mut known).unwrap();
        println!("{} of {} found in {:?}", known.len(), owners.len(), start.elapsed());
        let records: Vec<Record> = owners.iter().filter_map(record).collect();
        println!("versions {:?}", records.iter().map(|r| r.version).collect::<Vec<_>>());
        assert_eq!(records.len(), owners.len());
    }
}
