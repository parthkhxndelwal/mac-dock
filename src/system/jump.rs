//! The taskbar's jump lists: an app's own categories and tasks, or its recent files.

use crate::system::apps::{take, Identity};
use crate::ui::icons::{self, Tile};
use std::path::PathBuf;
use windows::core::{Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_IsDestListSeparator, PKEY_Title};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToBoolean, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::{IObjectArray, ITEMIDLIST};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Windows' own limit for everything except tasks.
const MAX_ITEMS: usize = 10;
const SHELL_ITEM: GUID = GUID::from_u128(0x9ac9fbe1_e0a2_4ad6_b4ee_e212013ea917);

#[derive(Clone)]
pub struct Launch {
    idlist: Vec<u8>,
    file: String,
    args: String,
    dir: String,
}

pub struct Entry {
    pub name: String,
    pub icon: Option<Tile>,
    pub launch: Launch,
}

pub struct Group {
    pub title: String,
    /// `None` is a separator.
    pub entries: Vec<Option<Entry>>,
}

impl Launch {
    pub fn run(&self) {
        let l = self.clone();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let (file, args, dir) = (HSTRING::from(&l.file), HSTRING::from(&l.args), HSTRING::from(&l.dir));
            let mut e = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            if l.idlist.is_empty() {
                e.lpFile = PCWSTR(file.as_ptr());
            } else {
                e.fMask = SEE_MASK_IDLIST;
                e.lpIDList = l.idlist.as_ptr() as *mut _;
            }
            if !args.is_empty() {
                e.lpParameters = PCWSTR(args.as_ptr());
            }
            if !dir.is_empty() {
                e.lpDirectory = PCWSTR(dir.as_ptr());
            }
            let _ = ShellExecuteExW(&mut e);
            CoUninitialize();
        });
    }
}

/// The name Windows gives an app's jump-list file: CRC-64 of its upper-case id in UTF-16.
fn file_hash(app_id: &str) -> u64 {
    let mut h = u64::MAX;
    for b in app_id.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes) {
        h ^= b as u64;
        for _ in 0..8 {
            h = if h & 1 == 1 { (h >> 1) ^ 0x92C6_4265_D321_39A4 } else { h >> 1 };
        }
    }
    h
}

/// Apps that never chose an id get one made from their path.
fn id_from_path(exe: &str) -> String {
    if exe.ends_with("\\explorer.exe") {
        return "Microsoft.Windows.Explorer".into();
    }
    let known = [
        ("SystemRoot", "\\system32", "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
        ("SystemRoot", "", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
        ("ProgramFiles(x86)", "", "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
        ("ProgramFiles", "", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
    ];
    for (var, sub, guid) in known {
        let Ok(base) = std::env::var(var) else { continue };
        let base = base.to_lowercase() + sub + "\\";
        if let Some(rest) = exe.strip_prefix(&base) {
            return format!("{guid}\\{rest}");
        }
    }
    exe.into()
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.data.get(self.at..self.at + 4)?.try_into().ok()?);
        self.at += 4;
        Some(v)
    }
    fn text(&mut self) -> Option<String> {
        let n = u16::from_le_bytes(self.data.get(self.at..self.at + 2)?.try_into().ok()?) as usize;
        let raw = self.data.get(self.at + 2..self.at + 2 + n * 2)?;
        self.at += 2 + n * 2;
        Some(String::from_utf16_lossy(
            &raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>(),
        ))
    }
    /// A saved COM object. Only the two kinds a jump list may hold are ever created.
    fn object(&mut self) -> Option<windows::core::IUnknown> {
        let g = self.data.get(self.at..self.at + 16)?;
        let id = GUID {
            data1: u32::from_le_bytes(g[0..4].try_into().ok()?),
            data2: u16::from_le_bytes(g[4..6].try_into().ok()?),
            data3: u16::from_le_bytes(g[6..8].try_into().ok()?),
            data4: g[8..16].try_into().ok()?,
        };
        if id != ShellLink && id != SHELL_ITEM {
            return None;
        }
        unsafe {
            let stream = SHCreateMemStream(Some(&self.data[self.at + 16..]))?;
            let p: IPersistStream = CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER).ok()?;
            p.Load(&stream).ok()?;
            let mut used = 0u64;
            stream.Seek(0, STREAM_SEEK_CUR, Some(&mut used)).ok()?;
            self.at += 16 + used as usize;
            p.cast().ok()
        }
    }
}

enum Category {
    Custom(String, Vec<windows::core::IUnknown>),
    Known(u32),
    Tasks(Vec<windows::core::IUnknown>),
}

fn parse(data: &[u8]) -> Vec<Category> {
    let mut r = Reader { data, at: 0 };
    let mut out = vec![];
    let mut read = || -> Option<()> {
        if r.u32()? != 2 {
            return None;
        }
        let count = r.u32()?;
        r.u32()?;
        for _ in 0..count.min(32) {
            let kind = r.u32()?;
            if kind == 1 {
                out.push(Category::Known(r.u32()?));
            } else {
                let title = if kind == 0 { r.text()? } else { String::new() };
                let n = r.u32()?.min(200);
                let mut objects = vec![];
                let mut whole = true;
                for _ in 0..n {
                    match r.object() {
                        Some(o) => objects.push(o),
                        None => {
                            whole = false;
                            break;
                        }
                    }
                }
                out.push(if kind == 0 { Category::Custom(title, objects) } else { Category::Tasks(objects) });
                if !whole {
                    return None; // keep what was readable
                }
            }
            if r.u32()? != 0xBABF_FBAB {
                return None;
            }
        }
        Some(())
    };
    let _ = read();
    out
}

unsafe fn idlist_bytes(p: *const ITEMIDLIST) -> Vec<u8> {
    if p.is_null() {
        vec![]
    } else {
        std::slice::from_raw_parts(p as *const u8, ILGetSize(Some(p)) as usize).to_vec()
    }
}

fn wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

unsafe fn from_link(l: &IShellLinkW, size: usize) -> Option<Option<Entry>> {
    let store: Option<IPropertyStore> = l.cast().ok();
    let separator = store
        .as_ref()
        .and_then(|s| s.GetValue(&PKEY_AppUserModel_IsDestListSeparator).ok())
        .is_some_and(|v| PropVariantToBoolean(&v).is_ok_and(|b| b.as_bool()));
    if separator {
        return Some(None);
    }
    let mut b = [0u16; 2048];
    let mut get = |f: &dyn Fn(&mut [u16]) -> bool| -> String {
        b.fill(0);
        if f(&mut b) {
            wide(&b)
        } else {
            String::new()
        }
    };
    let file = get(&|b| l.GetPath(b, std::ptr::null_mut(), 0).is_ok());
    let args = get(&|b| l.GetArguments(b).is_ok());
    let dir = get(&|b| l.GetWorkingDirectory(b).is_ok());
    let about = get(&|b| l.GetDescription(b).is_ok());
    let mut index = 0;
    let icon_file = {
        let mut b = [0u16; 1024];
        l.GetIconLocation(&mut b, &mut index).ok().map(|_| wide(&b)).unwrap_or_default()
    };
    let mut name = store
        .and_then(|s| s.GetValue(&PKEY_Title).ok())
        .and_then(|v| PropVariantToStringAlloc(&v).ok())
        .map(|p| take(p))
        .unwrap_or_default();
    if name.starts_with('@') {
        let mut b = [0u16; 512];
        name = SHLoadIndirectString(&HSTRING::from(&name), &mut b, None).map(|_| wide(&b)).unwrap_or_default();
    }
    if name.is_empty() {
        name = if about.is_empty() || about.starts_with('@') {
            PathBuf::from(&file).file_stem()?.to_string_lossy().into_owned()
        } else {
            about
        };
    }
    let pidl = l.GetIDList().unwrap_or(std::ptr::null_mut());
    let idlist = idlist_bytes(pidl);
    let icon = icons::from_file(&icon_file, index, size)
        .or_else(|| SHCreateItemFromIDList::<IShellItem>(pidl).ok().and_then(|i| icons::from_item(&i, size)));
    CoTaskMemFree(Some(pidl as *const _));
    if idlist.is_empty() && file.is_empty() {
        return None;
    }
    Some(Some(Entry { name, icon, launch: Launch { idlist, file, args, dir } }))
}

unsafe fn from_item(i: &IShellItem, exe: &str, size: usize) -> Option<Entry> {
    let name = take(i.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?);
    let icon = icons::from_item(i, size);
    let path = i.GetDisplayName(SIGDN_FILESYSPATH).map(|p| take(p)).unwrap_or_default();
    // Recent files reopen in this app, not in whatever their default happens to be.
    let launch = if !path.is_empty() && !exe.is_empty() && !exe.ends_with("\\explorer.exe") {
        Launch { idlist: vec![], file: exe.into(), args: format!("\"{path}\""), dir: String::new() }
    } else {
        let pidl = SHGetIDListFromObject(i).ok()?;
        let idlist = idlist_bytes(pidl);
        CoTaskMemFree(Some(pidl as *const _));
        Launch { idlist, file: path, args: String::new(), dir: String::new() }
    };
    Some(Entry { name, icon, launch })
}

fn entry(o: &windows::core::IUnknown, exe: &str, size: usize) -> Option<Option<Entry>> {
    unsafe {
        if let Ok(l) = o.cast::<IShellLinkW>() {
            return from_link(&l, size);
        }
        from_item(&o.cast::<IShellItem>().ok()?, exe, size).map(Some)
    }
}

fn documents(id: &str, frequent: bool, exe: &str, size: usize, max: usize) -> Vec<Option<Entry>> {
    unsafe {
        let list = || -> windows::core::Result<IObjectArray> {
            let d: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
            d.SetAppID(&HSTRING::from(id))?;
            d.GetList(if frequent { ADLT_FREQUENT } else { ADLT_RECENT }, max as u32)
        };
        let Ok(a) = list() else { return vec![] };
        (0..a.GetCount().unwrap_or(0)).filter_map(|n| entry(&a.GetAt(n).ok()?, exe, size)).take(max).collect()
    }
}

/// What the taskbar would list for this app. `ids` are its possible app ids, best first;
/// icons come back `size` pixels square.
pub fn groups(ids: &[Identity], size: usize) -> Vec<Group> {
    let exe = ids.iter().map(|i| i.exe.as_str()).find(|e| !e.is_empty()).unwrap_or("");
    let mut names: Vec<String> = ids.iter().map(|i| i.aumid.clone()).filter(|a| !a.is_empty()).collect();
    if !exe.is_empty() {
        names.push(id_from_path(exe));
    }
    let dir = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("Microsoft\\Windows\\Recent\\CustomDestinations");
    let own =
        names.iter().find_map(|n| std::fs::read(dir.join(format!("{:x}.customDestinations-ms", file_hash(n)))).ok());
    let categories = own.map(|d| parse(&d)).unwrap_or_default();

    let mut left = MAX_ITEMS;
    let mut out: Vec<Group> = vec![];
    let mut add = |title: &str, entries: Vec<Option<Entry>>| {
        if entries.iter().any(|e| e.is_some()) {
            out.push(Group { title: title.into(), entries });
        }
    };
    let recent = |frequent, max| {
        names.iter().map(|n| documents(n, frequent, exe, size, max)).find(|d| !d.is_empty()).unwrap_or_default()
    };
    let mut tasks = vec![];
    let mut listed = false;
    for c in &categories {
        match c {
            Category::Custom(title, o) => {
                listed = true;
                let e: Vec<_> = o.iter().take(left).filter_map(|o| entry(o, exe, size)).collect();
                left -= e.len();
                add(title, e);
            }
            Category::Known(k @ (1 | 2)) => {
                listed = true;
                let e = recent(*k == 1, left);
                left -= e.len();
                add(if *k == 1 { "Frequent" } else { "Recent" }, e);
            }
            Category::Known(_) => {}
            Category::Tasks(o) => tasks.extend(o.iter().filter_map(|o| entry(o, exe, size))),
        }
    }
    if !listed {
        let explorer = exe.ends_with("\\explorer.exe");
        add(if explorer { "Frequent" } else { "Recent" }, recent(explorer, left));
    }
    add("Tasks", tasks);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_known_file_names() {
        assert_eq!(file_hash("Microsoft.Windows.Explorer"), 0xf01b4d95cf55d32a);
        assert_eq!(file_hash("Chrome"), 0x5d696d521de238c3);
    }

    #[test]
    fn broken_files_are_harmless() {
        assert!(parse(&[]).is_empty());
        assert!(parse(&[9; 64]).is_empty());
        let mut cut = vec![2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 255, 255, 255, 255];
        cut.extend([7; 40]);
        assert!(matches!(&parse(&cut)[..], [Category::Tasks(t)] if t.is_empty()));
    }

    /// Prints real jump lists: cargo test lists -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lists() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for p in crate::system::apps::load_pins() {
            println!("== {} {:?}", p.name, p.id);
            for g in groups(&[p.id], 20) {
                println!("  [{}]", g.title);
                for e in g.entries {
                    println!(
                        "    {}",
                        e.map_or("---".into(), |e| format!(
                            "{:.12}... icon={} args={}",
                            e.name,
                            e.icon.is_some(),
                            !e.launch.args.is_empty()
                        ))
                    );
                }
            }
        }
    }
}
