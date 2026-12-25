//! Installed apps for the Start menu: names, icons, how often each is used, and the pins.
//!
//! One background thread reads them. It sleeps until asked to look again.

use crate::system::apps::take;
use crate::ui::icons::{self, Tile};
use std::collections::HashMap;
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{w, Interface, Result, HSTRING, PWSTR};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::Win32::UI::Shell::*;

#[derive(Clone, Default)]
pub struct Entry {
    /// What the app is called inside `shell:AppsFolder`.
    pub id: String,
    pub name: String,
    /// The program behind a desktop app.
    pub file: Option<String>,
    /// Its shortcut in Windows' Start menu.
    pub link: Option<String>,
    pub icon: Option<Arc<Tile>>,
    pub count: u32,
    /// When it was last opened and when its shortcut appeared, in Unix seconds. 0 is unknown.
    pub last: i64,
    pub since: i64,
}

impl Entry {
    /// What the shell opens.
    pub fn target(&self) -> String {
        format!("shell:AppsFolder\\{}", self.id)
    }
    /// What the dock should remember: the shortcut or program says which windows belong to it.
    pub fn dock_target(&self) -> String {
        self.link
            .clone()
            .or_else(|| self.file.clone().filter(|f| f.to_lowercase().ends_with(".exe")))
            .unwrap_or_else(|| self.target())
    }
    /// Uninstallers, manuals and web links: findable, but never put forward.
    pub fn is_extra(&self) -> bool {
        let n = self.name.to_lowercase();
        ["uninstall", "readme", "release notes", "documentation", "website", "user guide", "manual"]
            .iter()
            .any(|w| n.contains(w))
            || self.id.starts_with("http")
    }
}

pub static LATEST: Mutex<Option<Arc<Vec<Entry>>>> = Mutex::new(None);

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn unix(filetime: u64) -> i64 {
    if filetime == 0 {
        0
    } else {
        (filetime / 10_000_000) as i64 - 11_644_473_600
    }
}

fn read(id: &str) -> Vec<String> {
    std::fs::read_to_string(crate::settings::folder().join(id))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

fn write(file: &str, text: String) {
    let _ = std::fs::create_dir_all(crate::settings::folder());
    let _ = std::fs::write(crate::settings::folder().join(file), text);
}

const PINS: &str = "start-pins.txt";
const USED: &str = "start-used.txt";

/// None before there is a file.
pub fn load_pins() -> Option<Vec<String>> {
    crate::settings::folder().join(PINS).exists().then(|| read(PINS))
}

pub fn save_pins(ids: &[String]) {
    write(PINS, ids.iter().map(|i| format!("{i}\n")).collect());
}

/// The first set of pins: what is used most, then the everyday Windows apps.
pub fn first_pins(apps: &[Entry]) -> Vec<String> {
    const EVERYDAY: [&str; 10] = [
        "File Explorer",
        "Settings",
        "Microsoft Store",
        "Photos",
        "Calculator",
        "Notepad",
        "Snipping Tool",
        "Clock",
        "Camera",
        "Task Manager",
    ];
    let mut used: Vec<&Entry> = apps.iter().filter(|a| a.count > 0 && !a.is_extra()).collect();
    used.sort_by(|a, b| b.count.cmp(&a.count).then(b.last.cmp(&a.last)));
    let mut out: Vec<String> = vec![];
    let everyday = EVERYDAY.iter().filter_map(|n| apps.iter().find(|a| a.name.eq_ignore_ascii_case(n)));
    for a in used.into_iter().take(10).chain(everyday) {
        if out.len() < 18 && !out.contains(&a.id) {
            out.push(a.id.clone());
        }
    }
    out
}

/// Up to `most` apps that are not pinned: at most two that are new, then the last used.
pub fn recent(apps: &[Entry], pins: &[String], now: i64, most: usize) -> Vec<usize> {
    let free = |a: &Entry| !a.is_extra() && !pins.contains(&a.id);
    let mut fresh: Vec<usize> = (0..apps.len()).filter(|n| free(&apps[*n]) && is_new(&apps[*n], now)).collect();
    fresh.sort_by_key(|n| -apps[*n].since);
    fresh.truncate(2);
    let mut used: Vec<usize> =
        (0..apps.len()).filter(|n| free(&apps[*n]) && apps[*n].last > 0 && !fresh.contains(n)).collect();
    used.sort_by_key(|n| -apps[*n].last);
    fresh.extend(used);
    fresh.truncate(most);
    fresh
}

/// Installed within the last week and not opened yet.
pub fn is_new(a: &Entry, now: i64) -> bool {
    a.count == 0 && a.last == 0 && a.since > 0 && now - a.since < 7 * 86400
}

/// "Today", "Yesterday", "5 days ago". Days are counted back from now.
pub fn ago(then: i64, now: i64) -> String {
    match (now - then).max(0) {
        0..=3599 => "Just now".into(),
        s @ 3600..=86399 if s / 3600 == 1 => "1 hour ago".into(),
        s @ 3600..=86399 => format!("{} hours ago", s / 3600),
        s if s / 86400 == 1 => "Yesterday".into(),
        s if s / 86400 < 31 => format!("{} days ago", s / 86400),
        _ => "A while ago".into(),
    }
}

/// `count <tab> time <tab> id`
fn parse_used(line: &str) -> Option<(String, (u32, i64))> {
    let mut p = line.splitn(3, '\t');
    let (c, t) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    Some((p.next()?.to_string(), (c, t)))
}

/// Remember that an app was opened from our menu.
pub fn opened(id: &str) {
    let mut all: Vec<(String, (u32, i64))> = read(USED).iter().filter_map(|l| parse_used(l)).collect();
    match all.iter_mut().find(|(i, _)| i == id) {
        Some((_, u)) => *u = (u.0.saturating_add(1), now()),
        None => all.push((id.into(), (1, now()))),
    }
    write(USED, all.iter().map(|(i, (c, t))| format!("{c}\t{t}\t{i}\n")).collect());
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
            'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
            _ => c,
        })
        .collect()
}

/// (count, last opened) from one of Windows' own records of what was opened from the taskbar,
/// Start and Explorer.
fn parse_assist(b: &[u8]) -> Option<(u32, i64)> {
    let count = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?);
    let last = u64::from_le_bytes(b.get(60..68)?.try_into().ok()?);
    Some((count, unix(last)))
}

/// How often and when apps were opened, by lower-case id.
fn usage() -> HashMap<String, (u32, i64)> {
    let mut out = HashMap::new();
    unsafe {
        let mut key = HKEY::default();
        let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist\\{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}\\Count");
        if RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_READ, &mut key).is_ok() {
            for n in 0.. {
                let (mut name, mut len) = ([0u16; 1024], 1024u32);
                let (mut data, mut size) = ([0u8; 256], 256u32);
                let r = RegEnumValueW(
                    key,
                    n,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut size),
                );
                if r == windows::Win32::Foundation::ERROR_MORE_DATA {
                    continue;
                }
                if r.is_err() {
                    break;
                }
                if let Some(u) = parse_assist(&data[..size as usize]) {
                    out.insert(rot13(&String::from_utf16_lossy(&name[..len as usize])).to_lowercase(), u);
                }
            }
            let _ = RegCloseKey(key);
        }
    }
    for (id, (c, t)) in read(USED).iter().filter_map(|l| parse_used(l)) {
        // Windows may have counted the same openings, so do not add the two up.
        let u = out.entry(id.to_lowercase()).or_insert((0, 0));
        *u = (u.0.max(c), u.1.max(t));
    }
    out
}

/// Shortcuts in both Start menu folders: lower-case name to path and creation time.
fn links() -> HashMap<String, (String, i64)> {
    fn walk(dir: &Path, depth: u32, out: &mut HashMap<String, (String, i64)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() && depth > 0 {
                walk(&p, depth - 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                if let Some(s) = p.file_stem() {
                    out.entry(s.to_string_lossy().to_lowercase())
                        .or_insert((p.to_string_lossy().into_owned(), unix(m.creation_time())));
                }
            }
        }
    }
    let mut out = HashMap::new();
    for root in ["APPDATA", "PROGRAMDATA"] {
        if let Some(r) = std::env::var_os(root) {
            walk(&PathBuf::from(r).join("Microsoft\\Windows\\Start Menu\\Programs"), 6, &mut out);
        }
    }
    out
}

fn scan() -> Result<Vec<Entry>> {
    let (used, links) = (usage(), links());
    let mut out: Vec<Entry> = vec![];
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let (mut one, mut got) = ([None], 0);
            if all.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let text = |kind| item.GetDisplayName(kind).map(|p| take(p)).unwrap_or_default();
            let (name, id) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING));
            if name.is_empty() || id.is_empty() {
                continue;
            }
            let file = item
                .cast::<IShellItem2>()
                .and_then(|i| i.GetString(&PKEY_Link_TargetParsingPath))
                .map(|p| take(p))
                .ok()
                .filter(|f| Path::new(f).is_file());
            let link = links.get(&name.to_lowercase()).filter(|_| !id.contains('!'));
            let (count, last) = used.get(&id.to_lowercase()).copied().unwrap_or_default();
            out.push(Entry {
                id,
                name,
                file,
                link: link.map(|l| l.0.clone()),
                icon: None,
                count,
                last,
                since: link.map_or(0, |l| l.1),
            });
        }
    }
    out.sort_by_cached_key(|a| (letter(&a.name) != '#', a.name.to_lowercase()));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

/// The heading an app belongs under.
pub fn letter(name: &str) -> char {
    name.chars().next().filter(|c| c.is_alphabetic()).and_then(|c| c.to_uppercase().next()).unwrap_or('#')
}

// ---- The helper ----
//
// Looking through every app makes Windows load dozens of parts of itself, and it never lets go of
// the memory they took: some 40 MB for 3 MB of icons. So that happens in a process of its own, this
// same program started with --catalog, which hands over the result and ends.

const LIST: u8 = b'L';
const ICON: u8 = b'I';
const MOST: usize = 64 << 20; // no single piece is anywhere near this

fn put(w: &mut impl Write, b: &[u8]) -> io::Result<()> {
    w.write_all(&(b.len() as u32).to_le_bytes())?;
    w.write_all(b)
}

fn get(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > MOST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn put_number(w: &mut impl Write, n: i64) -> io::Result<()> {
    w.write_all(&n.to_le_bytes())
}

fn get_number(r: &mut impl Read) -> io::Result<i64> {
    let mut b = [0; 8];
    r.read_exact(&mut b)?;
    Ok(i64::from_le_bytes(b))
}

fn get_text(r: &mut impl Read) -> io::Result<String> {
    String::from_utf8(get(r)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn put_apps(w: &mut impl Write, apps: &[Entry]) -> io::Result<()> {
    put_number(w, apps.len() as i64)?;
    for a in apps {
        put(w, a.id.as_bytes())?;
        put(w, a.name.as_bytes())?;
        // Neither can be empty, so empty means there is none.
        put(w, a.file.as_deref().unwrap_or("").as_bytes())?;
        put(w, a.link.as_deref().unwrap_or("").as_bytes())?;
        for n in [a.count as i64, a.last, a.since] {
            put_number(w, n)?;
        }
    }
    Ok(())
}

fn get_apps(r: &mut impl Read) -> io::Result<Vec<Entry>> {
    let n = get_number(r)?;
    let mut out = vec![];
    for _ in 0..n {
        let (id, name) = (get_text(r)?, get_text(r)?);
        let mut maybe = || get_text(r).map(|t| Some(t).filter(|t| !t.is_empty()));
        let (file, link) = (maybe()?, maybe()?);
        out.push(Entry {
            id,
            name,
            file,
            link,
            icon: None,
            count: get_number(r)? as u32,
            last: get_number(r)?,
            since: get_number(r)?,
        });
    }
    Ok(out)
}

/// What the helper does: read the icon size and which icons are known already, answer with the
/// list, then with the missing icons, those of the first page first.
pub fn help() -> io::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let (mut r, mut w) = (io::stdin().lock(), io::BufWriter::new(io::stdout().lock()));
    let size = get_number(&mut r)? as usize;
    let known = (0..get_number(&mut r)?).map(|_| get_text(&mut r)).collect::<io::Result<HashSet<_>>>()?;
    let apps = scan().map_err(io::Error::other)?;
    w.write_all(&[LIST])?;
    put_apps(&mut w, &apps)?;
    w.flush()?;
    let pins = load_pins().unwrap_or_else(|| first_pins(&apps));
    let mut missing: Vec<&Entry> = apps.iter().filter(|a| !known.contains(&a.id)).collect();
    missing.sort_by_key(|a| (!pins.contains(&a.id), -a.last));
    for a in missing {
        w.write_all(&[ICON])?;
        put(&mut w, a.id.as_bytes())?;
        put(&mut w, &icons::app_tile(&a.target(), size).map_or(vec![], |t| t.px))?;
    }
    w.flush()
}

type Icons = HashMap<String, Option<Arc<Tile>>>;

/// Take in what the helper says. `publish` gets the apps whenever there is something worth showing.
fn listen(r: &mut impl Read, size: usize, icons: &mut Icons, mut publish: impl FnMut(&[Entry])) -> io::Result<()> {
    let mut apps: Vec<Entry> = vec![];
    let mut new = 0;
    loop {
        let mut kind = [0];
        if r.read(&mut kind)? == 0 {
            break;
        }
        match kind[0] {
            LIST => {
                apps = get_apps(r)?;
                icons.retain(|id, _| apps.iter().any(|a| a.id == *id));
                for a in &mut apps {
                    a.icon = icons.get(&a.id).cloned().flatten();
                }
                publish(&apps);
            }
            ICON => {
                let (id, px) = (get_text(r)?, get(r)?);
                let t = (px.len() == size * size * 4).then(|| Arc::new(Tile { size, px }));
                if let Some(a) = apps.iter_mut().find(|a| a.id == id) {
                    a.icon = t.clone();
                }
                icons.insert(id, t);
                new += 1;
                if new % 24 == 0 {
                    publish(&apps);
                }
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    if new % 24 != 0 {
        publish(&apps);
    }
    Ok(())
}

fn program() -> io::Result<PathBuf> {
    // Tests are not the dock, so they are told where it is.
    if cfg!(test) {
        return std::env::var_os("DOCK_EXE").map(PathBuf::from).ok_or(io::ErrorKind::NotFound.into());
    }
    std::env::current_exe()
}

fn ask_helper(size: usize, icons: &mut Icons, publish: impl FnMut(&[Entry])) -> io::Result<()> {
    let mut c = Command::new(program()?)
        .arg("--catalog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let mut tell = || -> io::Result<()> {
        let mut w = io::BufWriter::new(c.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?);
        put_number(&mut w, size as i64)?;
        put_number(&mut w, icons.len() as i64)?;
        for id in icons.keys() {
            put(&mut w, id.as_bytes())?;
        }
        w.flush()
    };
    let told = tell();
    let heard = match c.stdout.take() {
        Some(o) if told.is_ok() => listen(&mut io::BufReader::new(o), size, icons, publish),
        _ => told,
    };
    if heard.is_err() {
        let _ = c.kill();
    }
    let _ = c.wait();
    heard
}

/// Starts the thread. Send it the icon size in pixels to have it look again; `tell` is called
/// whenever there is more to show.
pub fn start(tell: impl Fn() + Send + 'static) -> Sender<usize> {
    let (ask, asked) = channel::<usize>();
    std::thread::spawn(move || {
        let mut icons = Icons::new();
        let mut size = 0;
        while let Ok(mut px) = asked.recv() {
            while let Ok(newer) = asked.try_recv() {
                px = newer;
            }
            if px != size {
                icons.clear();
                size = px;
            }
            // If it fails, what is on show stays, and the next time may go better.
            let _ = ask_helper(size, &mut icons, |apps| {
                *LATEST.lock().unwrap() = Some(Arc::new(apps.to_vec()));
                tell();
            });
        }
    });
    ask
}

/// Show a program's file in its folder.
pub fn show_file(path: &str) {
    let path = HSTRING::from(path);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let pidl = ILCreateFromPathW(&path);
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
        CoUninitialize();
    });
}

/// How long the last look may lie back before the menu asks for another.
pub const STALE: Duration = Duration::from_secs(20);

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn entry(name: &str, count: u32, last: i64, since: i64) -> Entry {
        Entry { id: format!("id.{name}"), name: name.into(), count, last, since, ..Default::default() }
    }

    #[test]
    fn the_helper_is_understood() {
        let mut a = entry("Émile", 3, 99, 0);
        a.file = Some("C:\\x.exe".into());
        let mut b = vec![LIST];
        put_apps(&mut b, &[a.clone(), entry("Plain", 0, 0, 7)]).unwrap();
        for (id, px) in [("id.Émile", vec![9u8; 16]), ("id.Plain", vec![])] {
            b.push(ICON);
            put(&mut b, id.as_bytes()).unwrap();
            put(&mut b, &px).unwrap();
        }
        let (mut icons, mut seen) = (Icons::from([("id.Gone".to_string(), None)]), vec![]);
        listen(&mut &b[..], 2, &mut icons, |l| seen.push(l.to_vec())).unwrap();
        assert_eq!(seen.len(), 2);
        let last = &seen[1];
        assert_eq!(
            (last[0].name.as_str(), last[0].file.as_deref(), last[0].link.as_deref(), last[0].count, last[0].last),
            ("Émile", Some("C:\\x.exe"), None, 3, 99)
        );
        assert!(last[0].icon.as_ref().is_some_and(|t| t.px == [9; 16]) && last[1].icon.is_none() && last[1].since == 7);
        assert!(icons.len() == 2 && icons["id.Plain"].is_none(), "known to have none, so never asked again");
        // Cut short or damaged: an error, not a crash.
        assert!(listen(&mut &b[..b.len() - 2], 2, &mut Icons::new(), |_| {}).is_err());
        assert!(listen(&mut &[LIST, 255, 255, 255, 255, 255, 255, 255, 127][..], 2, &mut Icons::new(), |_| {}).is_err());
        assert!(listen(&mut &b"?"[..], 2, &mut Icons::new(), |_| {}).is_err());
    }

    #[test]
    fn records_are_read_and_damaged_ones_skipped() {
        let mut b = [0u8; 72];
        b[4] = 7;
        b[60..68].copy_from_slice(&(11_644_473_600u64 * 10_000_000 + 50_000_000).to_le_bytes());
        assert_eq!(parse_assist(&b), Some((7, 5)));
        assert_eq!(parse_assist(&b[..16]), None);
        assert_eq!(parse_used("3\t99\tSome App\twith tab"), Some(("Some App\twith tab".into(), (3, 99))));
        assert_eq!(parse_used("nonsense"), None);
        assert_eq!(rot13("Zvpebfbsg.Cubgbf!1"), "Microsoft.Photos!1");
    }

    #[test]
    fn first_pins_are_the_most_used_then_the_everyday_ones() {
        let apps = [
            entry("Calculator", 1, 1, 0),
            entry("Editor", 9, 1, 0),
            entry("Uninstall Editor", 50, 1, 0),
            entry("Settings", 0, 0, 0),
            entry("Obscure", 0, 0, 0),
        ];
        assert_eq!(first_pins(&apps), ["id.Editor", "id.Calculator", "id.Settings"]);
    }

    #[test]
    fn recent_leaves_out_pins_and_shows_few_new_ones() {
        let now = 1_000_000_000;
        let day = 86400;
        let apps = [
            entry("Old", 3, now - 5 * day, 0),
            entry("Pinned", 9, now, 0),
            entry("New1", 0, 0, now - day),
            entry("New2", 0, 0, now - 2 * day),
            entry("New3", 0, 0, now - 3 * day),
            entry("Latest", 1, now - 60, now - day),
            entry("Never", 0, 0, now - 90 * day),
        ];
        let names: Vec<_> =
            recent(&apps, &["id.Pinned".into()], now, 6).into_iter().map(|n| apps[n].name.as_str()).collect();
        assert_eq!(names, ["New1", "New2", "Latest", "Old"]);
        assert_eq!(recent(&apps, &[], now, 3).len(), 3);
    }

    #[test]
    fn times_and_letters_read_well() {
        assert_eq!(
            [ago(0, 60), ago(0, 3700), ago(0, 7300), ago(0, 90_000), ago(0, 3 * 86400), ago(0, 99 * 86400)],
            ["Just now", "1 hour ago", "2 hours ago", "Yesterday", "3 days ago", "A while ago"]
        );
        assert_eq!([letter("7-Zip"), letter("éclair"), letter("notepad"), letter("")], ['#', 'É', 'N', '#']);
    }

    #[test]
    fn the_dock_gets_the_shortcut_where_there_is_one() {
        let mut a = entry("X", 0, 0, 0);
        assert_eq!(a.dock_target(), "shell:AppsFolder\\id.X");
        a.file = Some("C:\\x.exe".into());
        assert_eq!(a.dock_target(), "C:\\x.exe");
        a.link = Some("C:\\X.lnk".into());
        assert_eq!(a.dock_target(), "C:\\X.lnk");
    }

    /// Reads the real apps but prints only counts and times: cargo test --release real_scan -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_scan() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let t = std::time::Instant::now();
        let apps = scan().unwrap();
        println!(
            "{} apps in {:?}; {} files, {} shortcuts, {} used, {} new, {} first pins, {} recent",
            apps.len(),
            t.elapsed(),
            apps.iter().filter(|a| a.file.is_some()).count(),
            apps.iter().filter(|a| a.link.is_some()).count(),
            apps.iter().filter(|a| a.last > 0).count(),
            apps.iter().filter(|a| is_new(a, now())).count(),
            first_pins(&apps).len(),
            recent(&apps, &first_pins(&apps), now(), 6).len()
        );
        let t = std::time::Instant::now();
        let got = apps.iter().filter(|a| icons::app_tile(&a.target(), 58).is_some()).count();
        println!("{got} icons in {:?}", t.elapsed());
    }
}
