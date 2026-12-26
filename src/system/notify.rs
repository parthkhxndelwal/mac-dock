//! Notifications for the dock's own card, and Windows' pop-up kept out of sight.
//!
//! Everything starts from the pop-up window: when Windows opens it, the new notifications are read.
//! So Do not disturb and each app's own switches keep working, and nothing runs in between.
//! The pop-up is only moved off the screen, which Windows undoes by itself at the next one: if the
//! dock is gone, the pop-ups are back.
//!
//! Calls and alarms come with buttons. The dock shows those, and presses the real ones in the pop-up
//! where it lies. If it cannot, the pop-up comes back into view.

use super::toast::{self, Photo};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{w, Result, BSTR, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{NotificationKinds, UserNotification};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
    /// Name and id of the app that sent it.
    pub app: String,
    pub aumid: String,
    /// Of the person it is about.
    pub photo: Option<Photo>,
    /// Only calls and alarms have them. They stay up for as long as `ringing`.
    pub buttons: Vec<String>,
}

/// The most buttons the dock has room for.
const BUTTONS: i32 = 2;

enum Ask {
    Look,
    Press(usize, String),
}

/// New ones the dock has not picked up yet, oldest first.
pub static ARRIVED: Mutex<Vec<Note>> = Mutex::new(vec![]);

const FAR: i32 = -30000;
static POPUP: AtomicIsize = AtomicIsize::new(0);
/// Notifications can be read, so the pop-up may go.
static HIDING: AtomicBool = AtomicBool::new(false);
/// This one needs its pop-up after all.
static LET_IT: AtomicBool = AtomicBool::new(false);
/// Where Windows wanted the pop-up.
static WANTED: Mutex<(i32, i32)> = Mutex::new((0, 0));
static WAKE: OnceLock<Sender<Ask>> = OnceLock::new();
static RINGING: AtomicBool = AtomicBool::new(false);

/// Is the call or alarm still on?
pub fn ringing() -> bool {
    RINGING.load(SeqCst)
}

/// Press one of its buttons.
pub fn press(n: usize, name: &str) {
    // Whatever answers may come to the front.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Some(w) = WAKE.get() {
        let _ = w.send(Ask::Press(n, name.into()));
    }
}

fn popup() -> HWND {
    HWND(POPUP.load(SeqCst) as *mut _)
}

fn cloaked(h: HWND) -> bool {
    let mut v = 1u32;
    let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as *mut _, 4) };
    v != 0
}

fn put(h: HWND, x: i32, y: i32) {
    let _ =
        unsafe { SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
}

unsafe extern "system" fn moved(_: HWINEVENTHOOK, event: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || h != popup() {
        return;
    }
    if event == EVENT_OBJECT_CLOAKED {
        LET_IT.store(false, SeqCst);
        return;
    }
    let mut r = RECT::default();
    let _ = GetWindowRect(h, &mut r);
    let shown = !cloaked(h);
    // It opens with no height and nothing in it: catch it there, before the first picture.
    if !shown && r.bottom <= r.top {
        return;
    }
    if r.left > FAR / 2 {
        *WANTED.lock().unwrap() = (r.left, r.top);
        if HIDING.load(SeqCst) && !LET_IT.load(SeqCst) {
            put(h, FAR, r.top);
        }
    }
    if shown {
        if let Some(w) = WAKE.get() {
            let _ = w.send(Ask::Look);
        }
    }
}

/// Once it has closed, leave it where Windows had it, in case the dock is gone by the next one.
fn put_back() {
    let (h, mut r) = (popup(), RECT::default());
    if unsafe { GetWindowRect(h, &mut r) }.is_ok() && r.left < FAR / 2 && r.bottom <= r.top && cloaked(h) {
        let (x, y) = *WANTED.lock().unwrap();
        put(h, x, y);
    }
}

/// Follow the pop-up window, which belongs to a Windows process that comes and goes.
fn follow() {
    unsafe {
        let mut hooks: Vec<HWINEVENTHOOK> = vec![];
        let look = |hooks: &mut Vec<HWINEVENTHOOK>| {
            if IsWindow(Some(popup())).as_bool() {
                return;
            }
            for k in hooks.drain(..) {
                let _ = UnhookWinEvent(k);
            }
            let h =
                FindWindowExW(None, None, w!("Windows.UI.Core.CoreWindow"), w!("New notification")).unwrap_or_default();
            POPUP.store(h.0 as isize, SeqCst);
            let mut process = 0;
            if !h.is_invalid() && GetWindowThreadProcessId(h, Some(&mut process)) != 0 {
                for (a, b) in [
                    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
                    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
                ] {
                    hooks.push(SetWinEventHook(a, b, None, Some(moved), process, 0, WINEVENT_OUTOFCONTEXT));
                }
            }
        };
        look(&mut hooks);
        SetTimer(None, 0, 1000, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            look(&mut hooks);
            put_back();
            DispatchMessageW(&m);
        }
    }
}

/// Is a call or an alarm on show? `None` while the pop-up is still empty.
fn urgent(u: &IUIAutomation) -> Option<bool> {
    let has = |id: &str| unsafe {
        let c = u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from(id)))?;
        u.ElementFromHandle(popup())?.FindFirst(TreeScope_Descendants, &c)
    };
    if has("PriorityToastView").is_ok() {
        return Some(true);
    }
    has("NormalToastView").is_ok().then_some(false)
}

fn by_id(u: &IUIAutomation, id: &str) -> Result<IUIAutomationCondition> {
    unsafe { u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from(id))) }
}

/// The one call or alarm on show, with its buttons. An error if it is more than the dock can show.
fn call(u: &IUIAutomation) -> Result<(Note, Vec<IUIAutomationElement>)> {
    unsafe {
        let views = u.ElementFromHandle(popup())?.FindAll(TreeScope_Descendants, &by_id(u, "PriorityToastView")?)?;
        if views.Length()? != 1 {
            return Err(E_FAIL.into());
        }
        let view = views.GetElement(0)?;
        let text = |id| view.FindFirst(TreeScope_Descendants, &by_id(u, id)?)?.CurrentName();
        let found = view.FindAll(TreeScope_Descendants, &by_id(u, "VerbButton")?)?;
        let n = found.Length()?;
        if !(1..=BUTTONS).contains(&n) {
            return Err(E_FAIL.into());
        }
        let list = (0..n).map(|i| found.GetElement(i)).collect::<Result<Vec<_>>>()?;
        let buttons = list.iter().map(|b| b.CurrentName().map(|n| n.to_string())).collect::<Result<Vec<_>>>()?;
        if buttons.iter().any(|b| b.trim().is_empty()) {
            return Err(E_FAIL.into()); // a picture only: the dock could not say what it does
        }
        let lines = [text("Title"), text("MessageText")].map(|t| t.unwrap_or_default().to_string());
        let app = text("SenderName").unwrap_or_default().to_string();
        let n = note(&lines, &app, "").ok_or(E_FAIL)?;
        Ok((Note { buttons, ..n }, list))
    }
}

fn press_real(u: &IUIAutomation, n: usize, name: &str) -> Result<()> {
    let (now, list) = call(u)?;
    if now.buttons.get(n).map(String::as_str) != Some(name) {
        return Err(E_FAIL.into());
    }
    unsafe { list[n].GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke() }
}

fn let_it() {
    // Once it has closed nobody would take this back, and the next pop-up would stay in view.
    if !cloaked(popup()) && !LET_IT.swap(true, SeqCst) {
        let (x, y) = *WANTED.lock().unwrap();
        put(popup(), x, y);
    }
}

/// The first line is the title. With only one line, the app's name is.
fn note(lines: &[String], app: &str, aumid: &str) -> Option<Note> {
    let mut l = lines.iter().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty());
    let (first, rest) = (l.next()?, l.collect::<Vec<_>>().join(" "));
    let (title, body) = if rest.is_empty() && !app.is_empty() { (app.to_string(), first) } else { (first, rest) };
    Some(Note { title, body, app: app.into(), aumid: aumid.into(), ..Default::default() })
}

/// Some apps send the name of a text in their own files instead of the text itself. Nothing if it
/// cannot be found: a name like that means nothing to anyone.
fn resolve(text: String, package: &str) -> String {
    let Some(name) = text.strip_prefix("ms-resource:") else { return text };
    let ask = |name: &str| {
        let mut out = [0u16; 1024];
        let from = HSTRING::from(format!("@{{{package}?ms-resource:{name}}}"));
        unsafe { SHLoadIndirectString(&from, &mut out, None) }.ok()?;
        let n = out.iter().position(|c| *c == 0)?;
        Some(String::from_utf16_lossy(&out[..n])).filter(|t| !t.is_empty())
    };
    if package.is_empty() {
        return String::new();
    }
    ask(name).or_else(|| ask(&format!("Resources/{name}"))).unwrap_or_default()
}

/// Is `n`, from the notification centre, the call or alarm `c` that is on show?
fn same(c: &Note, n: &Note) -> bool {
    c.title == n.title || c.title == n.body || (!c.body.is_empty() && c.body == n.body)
}

fn describe(n: &UserNotification) -> Result<Option<Note>> {
    let info = n.AppInfo();
    let package =
        info.as_ref().ok().and_then(|i| i.Package().ok()?.Id().ok()?.FullName().ok()).unwrap_or_default().to_string();
    let (mut raw, mut lines) = (vec![], vec![]);
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            raw.push(t.Text()?.to_string());
            lines.push(resolve(raw[raw.len() - 1].clone(), &package));
        }
        if !lines.is_empty() {
            break;
        }
    }
    let name =
        info.as_ref().ok().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).unwrap_or_default().to_string();
    let id = info.as_ref().ok().and_then(|i| i.AppUserModelId().ok()).unwrap_or_default().to_string();
    let from = info.ok().and_then(|i| i.Package().ok());
    Ok(note(&lines, &name, &id).map(|n| Note { photo: toast::photo(&id, &raw, from.as_ref()), ..n }))
}

/// The numbers of everything in the notification centre.
fn ids(l: &UserNotificationListener) -> Result<HashSet<u32>> {
    l.GetNotificationsAsync(NotificationKinds::Toast)?.get()?.into_iter().map(|n| n.Id()).collect()
}

/// Everything in the notification centre that is not in `seen`, which is brought up to date.
fn fresh(l: &UserNotificationListener, seen: &mut HashSet<u32>) -> Result<Vec<Note>> {
    let (mut ids, mut new) = (HashSet::new(), vec![]);
    for n in l.GetNotificationsAsync(NotificationKinds::Toast)?.get()? {
        let id = n.Id()?;
        ids.insert(id);
        if !seen.contains(&id) {
            if let Ok(Some(d)) = describe(&n) {
                new.push((n.CreationTime().map_or(0, |t| t.UniversalTime), d));
            }
        }
    }
    *seen = ids;
    new.sort_by_key(|n| n.0);
    Ok(new.into_iter().map(|n| n.1).collect())
}

/// Collect notifications in `ARRIVED`; `changed` runs after each batch.
pub fn start(changed: impl Fn() + Send + 'static) {
    let (tx, rx) = channel();
    if WAKE.set(tx).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Ok(l) = UserNotificationListener::Current() else { return };
        if l.GetAccessStatus() != Ok(UserNotificationListenerAccessStatus::Allowed) {
            return; // not ours to read: Windows goes on showing them
        }
        let Ok(u) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
        else {
            return;
        };
        // What is there already is old news.
        let old = ids(&l);
        HIDING.store(old.is_ok(), SeqCst);
        let mut seen = old.unwrap_or_default();
        std::thread::spawn(follow);
        let mut shown: Option<Note> = None; // the call or alarm the dock was given
        while let Ok(first) = rx.recv() {
            let (mut quiet, mut asks) = (Instant::now(), vec![first]);
            // More can join while the pop-up is up, without it opening again.
            while !cloaked(popup()) || quiet.elapsed() < Duration::from_millis(600) {
                for a in asks.drain(..) {
                    if let Ask::Press(n, name) = a {
                        if press_real(&u, n, &name).is_err() {
                            let_it();
                        }
                    }
                }
                let asked = Instant::now();
                let mut kind = urgent(&u);
                while kind.is_none() && asked.elapsed() < Duration::from_millis(500) && !cloaked(popup()) {
                    std::thread::sleep(Duration::from_millis(30));
                    kind = urgent(&u);
                }
                let ringing = kind == Some(true) && !cloaked(popup());
                let (mut arrived, mut others) = (vec![], vec![]);
                match call(&u) {
                    Ok((c, _)) if ringing && !LET_IT.load(SeqCst) => {
                        if shown.as_ref() != Some(&c) {
                            shown = Some(c.clone());
                            arrived.push(c);
                        }
                    }
                    _ => {
                        // One that is just closing has lost its buttons too: look again first.
                        if ringing && shown.take().is_none() {
                            let_it();
                        }
                    }
                }
                match fresh(&l, &mut seen) {
                    Ok(new) => {
                        HIDING.store(true, SeqCst);
                        if !LET_IT.load(SeqCst) {
                            // The call itself is in there too, now or a moment later. It is not news,
                            // but it tells which app is ringing.
                            let alone = new.len() == 1 && !arrived.is_empty();
                            for n in new {
                                match &shown {
                                    Some(c) if alone || same(c, &n) => {
                                        arrived = vec![Note { aumid: n.aumid, photo: n.photo, ..c.clone() }]
                                    }
                                    _ => others.push(n),
                                }
                            }
                        }
                    }
                    Err(_) => {
                        HIDING.store(false, SeqCst);
                        let_it();
                    }
                }
                arrived.append(&mut others);
                let over = RINGING.swap(shown.is_some(), SeqCst) && shown.is_none();
                if over || !arrived.is_empty() {
                    ARRIVED.lock().unwrap().extend(arrived);
                    changed();
                }
                if let Ok(a) = rx.recv_timeout(Duration::from_millis(400)) {
                    quiet = Instant::now();
                    asks.push(a);
                }
                asks.extend(rx.try_iter());
            }
            LET_IT.store(false, SeqCst);
            shown = None;
            if RINGING.swap(false, SeqCst) {
                changed();
            }
        }
    });
}

/// What a button does, going by its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Answer,
    Decline,
    Snooze,
    Dismiss,
    Again,
    Other,
}

pub fn act(name: &str) -> Act {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["declin", "reject", "hang up", "ignore", "end call"]) {
        Act::Decline
    } else if has(&["answer", "accept", "join", "pick up"]) {
        Act::Answer
    } else if has(&["restart", "again", "repeat"]) {
        Act::Again
    } else if has(&["snooze", "later"]) {
        Act::Snooze
    } else if has(&["dismiss", "stop", "close", "done"]) {
        Act::Dismiss
    } else {
        Act::Other
    }
}

/// Is this a call, rather than an alarm or a reminder?
pub fn is_call(buttons: &[String]) -> bool {
    buttons.iter().any(|b| matches!(act(b), Act::Answer | Act::Decline))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_alarms_are_told_apart() {
        let call = |l: &[&str]| is_call(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(call(&["Answer", "Decline"]) && call(&["Accept with video", "Ignore"]));
        assert!(!call(&["Snooze", "Dismiss"]) && !call(&["Stop"]) && !call(&["Open"]));
        assert_eq!((act("Hang up"), act("Remind me later"), act("Open")), (Act::Decline, Act::Snooze, Act::Other));
    }

    #[test]
    fn the_ringing_one_is_recognised() {
        let n = |t: &str, b: &str| Note { title: t.into(), body: b.into(), ..Default::default() };
        assert!(same(&n("Timer done", "10 seconds"), &n("Timer done", "10 seconds 11:55")));
        assert!(same(&n("Asha", "Incoming call"), &n("Phone", "Asha")));
        assert!(!same(&n("Asha", ""), &n("Ravi", "")));
    }

    #[test]
    fn unknown_text_names_are_left_out() {
        assert_eq!(resolve("Hello".into(), ""), "Hello");
        assert_eq!(resolve("ms-resource:TimerDoneText".into(), ""), "");
        assert_eq!(resolve("ms-resource:Nope".into(), "No.Such.Package_1.0.0.0_x64__abc"), "");
    }

    /// How long each step takes with everything now in the notification centre.
    #[test]
    #[ignore]
    fn notification_speed() {
        let l = UserNotificationListener::Current().unwrap();
        for _ in 0..2 {
            let t = Instant::now();
            let all = l.GetNotificationsAsync(NotificationKinds::Toast).unwrap().get().unwrap();
            println!("list of {}: {:?}", all.Size().unwrap(), t.elapsed());
            let t = Instant::now();
            let newest = all.into_iter().max_by_key(|n| n.Id().unwrap()).unwrap();
            println!("ids: {:?}", t.elapsed());
            let t = Instant::now();
            let n = describe(&newest).unwrap().unwrap();
            println!("newest, photo {}: {:?}", n.photo.is_some(), t.elapsed());
            let t = Instant::now();
            let h = windows::UI::Notifications::ToastNotificationManager::History().unwrap();
            let h = h.GetHistoryWithId(&HSTRING::from(&n.aumid)).unwrap();
            println!("history of {}: {:?}", h.Size().unwrap(), t.elapsed());
        }
    }

    /// Needs the Clock app: cargo test clock_text -- --ignored
    #[test]
    #[ignore]
    fn clock_text() {
        assert_eq!(resolve("ms-resource:TimerDoneText".into(), &std::env::var("CLOCK").unwrap()), "Timer done");
    }

    #[test]
    fn lines_become_title_and_body() {
        let n = |l: &[&str], app| {
            note(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>(), app, "id").map(|n| (n.title, n.body))
        };
        assert_eq!(
            n(&["Asha", "On my way\r\n  now", "via web"], "Chat"),
            Some(("Asha".into(), "On my way now via web".into()))
        );
        assert_eq!(n(&["Update ready"], "Store"), Some(("Store".into(), "Update ready".into())));
        assert_eq!(n(&["", "Update ready"], ""), Some(("Update ready".into(), "".into())));
        assert_eq!(n(&["  "], "Store"), None);
    }
}
