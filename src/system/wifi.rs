//! Wi-Fi networks: listing, joining with or without a password, and why it did not work.
//!
//! Passwords go from the keyboard to Windows, or from Windows to the clipboard when the user asks.
//! They are never logged, never kept, and never part of what the panel's state holds.

use crate::system::controls::{is_on, radio, radios, switch, Attempt, Phase, Read, State};
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR};
use windows::Devices::Radios::RadioKind;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;

/// Text that must not show up in debug output.
#[derive(Clone, PartialEq, Default)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("(secret)")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Auth {
    /// Not told: saved networks that are not known to be near.
    #[default]
    Unknown,
    Open,
    Owe,
    Wpa,
    Wpa2,
    Wpa3,
    /// Company logins and the like, which need more than a password.
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub name: String,
    pub ssid: Vec<u8>,
    pub auth: Auth,
    /// Saved in Windows under this name, so it can be joined without a password.
    pub profile: Option<String>,
    pub signal: u32,
    pub secure: bool,
    pub joined: bool,
}

impl Network {
    pub fn takes_password(&self) -> bool {
        matches!(self.auth, Auth::Wpa | Auth::Wpa2 | Auth::Wpa3)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Reach {
    #[default]
    Internet,
    Local,
    /// A sign-in page stands in the way, as in hotels and cafes.
    Portal,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Net {
    Wifi(bool),
    List,
    Join(u32, Network, Option<Secret>),
    GiveUp,
    Leave,
    Forget(String),
    /// From Windows: event, profile name, reason.
    Told(i32, String, u32),
    Stop,
}

/// Fits WPA: 8 to 63 plain characters, or 64 hex digits.
pub fn valid_password(p: &str) -> bool {
    let plain = p.chars().all(|c| (' '..='~').contains(&c));
    plain && ((8..=63).contains(&p.len()) || (p.len() == 64 && p.chars().all(|c| c.is_ascii_hexdigit())))
}

// ---- Why joining failed ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Password,
    Range,
    Refused,
    Slow,
    Denied,
    Unsupported,
    Unknown(u32),
}

fn judge(reason: u32) -> Problem {
    match reason {
        WLAN_REASON_CODE_KEY_MISMATCH
        | WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED
        | WLAN_REASON_CODE_MSMSEC_KEY_START_TIMEOUT
        | WLAN_REASON_CODE_MSMSEC_KEY_SUCCESS_TIMEOUT
        | WLAN_REASON_CODE_MSMSEC_KEY_FORMAT
        | WLAN_REASON_CODE_MSMSEC_PROFILE_PSK_LENGTH
        | WLAN_REASON_CODE_MSMSEC_PROFILE_KEYMATERIAL_CHAR
        | WLAN_REASON_CODE_MSMSEC_PROFILE_WRONG_KEYTYPE
        | WLAN_REASON_CODE_SECURITY_FAILURE
        | WLAN_REASON_CODE_SECURITY_TIMEOUT
        | WLAN_REASON_CODE_START_SECURITY_FAILURE
        | WLAN_REASON_CODE_TOO_MANY_SECURITY_ATTEMPTS => Problem::Password,
        WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE | WLAN_REASON_CODE_NOT_VISIBLE | WLAN_REASON_CODE_NO_VISIBLE_AP => {
            Problem::Range
        }
        WLAN_REASON_CODE_ASSOCIATION_FAILURE | WLAN_REASON_CODE_PRE_SECURITY_FAILURE => Problem::Refused,
        WLAN_REASON_CODE_ASSOCIATION_TIMEOUT | WLAN_REASON_CODE_DISCONNECT_TIMEOUT => Problem::Slow,
        WLAN_REASON_CODE_NETWORK_NOT_COMPATIBLE
        | WLAN_REASON_CODE_UNSUPPORTED_SECURITY_SET
        | WLAN_REASON_CODE_UNSUPPORTED_SECURITY_SET_BY_OS => Problem::Unsupported,
        r => Problem::Unknown(r),
    }
}

fn explain(p: Problem) -> String {
    match p {
        Problem::Password => "Wrong password. Try again".into(),
        Problem::Range => "Not in range right now".into(),
        Problem::Refused => "The network refused the connection".into(),
        Problem::Slow => "No answer. Try moving closer".into(),
        Problem::Denied => "Windows did not allow this".into(),
        Problem::Unsupported => "This PC cannot use this network".into(),
        Problem::Unknown(r) => {
            let text = [0u16; 256];
            unsafe { WlanReasonCodeToString(r, &text, None) };
            // Written to through the shared reference, so read it back without assumptions.
            let text: Vec<u16> =
                (0..256).map(|i| unsafe { std::ptr::read_volatile(&text[i]) }).take_while(|c| *c != 0).collect();
            let t = String::from_utf16_lossy(&text);
            if t.trim().is_empty() {
                format!("Could not connect (code {r})")
            } else {
                t.trim().trim_end_matches('.').to_string()
            }
        }
    }
}

// ---- Profiles ----

fn escaped(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&apos;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn unescaped(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn key_xml(p: &str) -> String {
    let kind = if p.len() == 64 { "networkKey" } else { "passPhrase" };
    format!(
        "<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
        escaped(p)
    )
}

/// A new profile. `None` if this kind of network needs more than we can ask for.
fn new_profile(n: &Network, password: Option<&str>) -> Option<String> {
    let (auth, cipher) = match n.auth {
        Auth::Open => ("open", "none"),
        Auth::Owe => ("OWE", "AES"),
        Auth::Wpa => ("WPAPSK", "TKIP"),
        Auth::Wpa2 => ("WPA2PSK", "AES"),
        Auth::Wpa3 => ("WPA3SAE", "AES"),
        Auth::Unknown | Auth::Other => return None,
    };
    if n.takes_password() != password.is_some() {
        return None;
    }
    let hex: String = n.ssid.iter().map(|b| format!("{b:02X}")).collect();
    let name = escaped(&n.name);
    // Open networks are not joined again without being asked: anyone can use the same name.
    let mode = if password.is_some() { "auto" } else { "manual" };
    Some(format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>{mode}</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{cipher}</encryption><useOneX>false</useOneX></authEncryption>{}</security></MSM></WLANProfile>",
        password.map(key_xml).unwrap_or_default()
    ))
}

/// The same profile with another password. `None` if it has none to replace.
fn with_password(xml: &str, password: &str) -> Option<String> {
    let from = xml.find("<sharedKey>")?;
    let to = from + xml[from..].find("</sharedKey>")? + "</sharedKey>".len();
    Some(format!("{}{}{}", &xml[..from], key_xml(password), &xml[to..]))
}

fn password_in(xml: &str) -> Option<String> {
    let from = xml.find("<keyMaterial>")? + "<keyMaterial>".len();
    let to = from + xml[from..].find("</keyMaterial>")?;
    (!xml.contains("<protected>true</protected>")).then(|| unescaped(&xml[from..to]))
}

// ---- Windows ----

pub struct Wlan {
    handle: HANDLE,
    card: GUID,
    /// Where Windows' events go. Freed after the handle is closed, which waits for the last one.
    told: Option<*mut Sender<Net>>,
}

unsafe extern "system" fn on_event(d: *mut L2_NOTIFICATION_DATA, to: *mut c_void) {
    let d = &*d;
    if d.NotificationSource == WLAN_NOTIFICATION_SOURCE_ACM
        && !d.pData.is_null()
        && d.dwDataSize as usize >= size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>()
    {
        let event = d.NotificationCode as i32;
        if [
            wlan_notification_acm_connection_complete.0,
            wlan_notification_acm_connection_attempt_fail.0,
            wlan_notification_acm_disconnected.0,
        ]
        .contains(&event)
        {
            let c = &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
            let _ = (*(to as *const Sender<Net>)).send(Net::Told(event, text(&c.strProfileName), c.wlanReasonCode));
        }
    }
}

fn text(t: &[u16]) -> String {
    String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())])
}

impl Wlan {
    pub fn new(events: Option<Sender<Net>>) -> Option<Self> {
        unsafe {
            let (mut version, mut handle) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
                return None;
            }
            let mut list = std::ptr::null_mut();
            let mut card = None;
            if WlanEnumInterfaces(handle, None, &mut list) == 0 {
                if (*list).dwNumberOfItems > 0 {
                    card = Some((*list).InterfaceInfo[0].InterfaceGuid);
                }
                WlanFreeMemory(list as *const _);
            }
            let Some(card) = card else {
                WlanCloseHandle(handle, None);
                return None;
            };
            let told = events.map(|e| Box::into_raw(Box::new(e)));
            if let Some(t) = told {
                WlanRegisterNotification(
                    handle,
                    WLAN_NOTIFICATION_SOURCE_ACM,
                    false,
                    Some(on_event),
                    Some(t as *const c_void),
                    None,
                    None,
                );
            }
            Some(Wlan { handle, card, told })
        }
    }

    fn scan(&self) {
        unsafe { WlanScan(self.handle, &self.card, None, None, None) };
    }

    /// Networks nearby, or the error: 5 when Windows wants location to be on.
    pub fn list(&self) -> Result<Vec<Network>, u32> {
        unsafe {
            let mut list = std::ptr::null_mut();
            let e = WlanGetAvailableNetworkList(self.handle, &self.card, 0, None, &mut list);
            if e != 0 {
                return Err(e);
            }
            let all = std::slice::from_raw_parts((*list).Network.as_ptr(), (*list).dwNumberOfItems as usize);
            let found = all
                .iter()
                .map(|n| {
                    let ssid = &n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)];
                    let profile = text(&n.strProfileName);
                    Network {
                        name: String::from_utf8_lossy(ssid).into_owned(),
                        ssid: ssid.to_vec(),
                        auth: match n.dot11DefaultAuthAlgorithm {
                            DOT11_AUTH_ALGO_80211_OPEN if !n.bSecurityEnabled.as_bool() => Auth::Open,
                            DOT11_AUTH_ALGO_OWE => Auth::Owe,
                            DOT11_AUTH_ALGO_WPA_PSK => Auth::Wpa,
                            DOT11_AUTH_ALGO_RSNA_PSK => Auth::Wpa2,
                            DOT11_AUTH_ALGO_WPA3_SAE => Auth::Wpa3,
                            _ => Auth::Other,
                        },
                        profile: (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && !profile.is_empty())
                            .then_some(profile),
                        signal: n.wlanSignalQuality,
                        secure: n.bSecurityEnabled.as_bool(),
                        joined: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    }
                })
                .collect();
            WlanFreeMemory(list as *const _);
            Ok(tidy(found))
        }
    }

    /// Saved networks, near or not. Names only.
    pub fn saved(&self) -> Option<Vec<Network>> {
        unsafe {
            let mut list = std::ptr::null_mut();
            if WlanGetProfileList(self.handle, &self.card, None, &mut list) != 0 {
                return None;
            }
            let all = std::slice::from_raw_parts((*list).ProfileInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            let found = all
                .iter()
                .map(|p| text(&p.strProfileName))
                .map(|n| Network { name: n.clone(), profile: Some(n), ..Default::default() })
                .collect();
            WlanFreeMemory(list as *const _);
            Some(found)
        }
    }

    /// A saved profile and its flags. The password in it stays encrypted unless `clear`.
    fn profile(&self, name: &str, clear: bool) -> Result<(String, u32), u32> {
        unsafe {
            let (mut xml, mut flags) = (PWSTR::null(), if clear { WLAN_PROFILE_GET_PLAINTEXT_KEY } else { 0 });
            let e =
                WlanGetProfile(self.handle, &self.card, &HSTRING::from(name), None, &mut xml, Some(&mut flags), None);
            if e != 0 || xml.is_null() {
                return Err(e);
            }
            let t = xml.to_string().unwrap_or_default();
            if clear {
                std::ptr::write_bytes(xml.0, 0, xml.len());
            }
            WlanFreeMemory(xml.0 as *const _);
            Ok((t, flags))
        }
    }

    fn save(&self, xml: &str, flags: u32, over: bool) -> Result<(), Problem> {
        let mut reason = 0;
        let e = unsafe {
            WlanSetProfile(
                self.handle,
                &self.card,
                flags & WLAN_PROFILE_USER,
                &HSTRING::from(xml),
                PCWSTR::null(),
                over,
                None,
                &mut reason,
            )
        };
        match WIN32_ERROR(e) {
            ERROR_SUCCESS => Ok(()),
            // Not allowed for everyone on this PC: for this user alone, then.
            ERROR_ACCESS_DENIED if flags & WLAN_PROFILE_USER == 0 && !over => self.save(xml, WLAN_PROFILE_USER, over),
            ERROR_ACCESS_DENIED => Err(Problem::Denied),
            _ if reason != 0 => Err(judge(reason)),
            _ => Err(Problem::Unknown(e)),
        }
    }

    fn forget(&self, profile: &str) -> bool {
        unsafe { WlanDeleteProfile(self.handle, &self.card, &HSTRING::from(profile), None) == 0 }
    }

    fn connect(&self, profile: &str) -> bool {
        let name = HSTRING::from(profile);
        let p = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            dot11BssType: dot11_BSS_type_any,
            ..Default::default()
        };
        unsafe { WlanConnect(self.handle, &self.card, &p, None) == 0 }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.handle, None);
            if let Some(t) = self.told {
                drop(Box::from_raw(t));
            }
        }
    }
}

/// The saved password of a network, for the clipboard. Only ever read when the user asks.
pub fn saved_password(profile: &str) -> Result<Secret, &'static str> {
    let w = Wlan::new(None).ok_or("Wi-Fi is not available")?;
    let (xml, _) = w.profile(profile, true).map_err(|_| "Windows did not allow this")?;
    if !xml.contains("<keyMaterial>") {
        return Err("This network has no password");
    }
    password_in(&xml).map(Secret).ok_or("Windows only shows it to administrators")
}

/// One row per network: Windows lists a saved one twice. Current first, then saved, then strongest.
pub fn tidy(found: Vec<Network>) -> Vec<Network> {
    let mut out: Vec<Network> = vec![];
    for n in found.into_iter().filter(|n| !n.name.is_empty()) {
        match out.iter_mut().find(|o| o.name == n.name) {
            Some(o) => {
                o.signal = o.signal.max(n.signal);
                o.joined |= n.joined;
                o.secure |= n.secure;
                o.profile = o.profile.take().or(n.profile);
            }
            None => out.push(n),
        }
    }
    out.sort_by_key(|n| (!n.joined, n.profile.is_none(), std::cmp::Reverse(n.signal)));
    out
}

/// Keeps the list still while it is being used: rows stay where they are, new ones go to the end,
/// and a network must be missing for a while before it goes. Scans often skip one that is there.
#[derive(Default)]
struct Steady {
    rows: Vec<(Network, u32)>,
    saved_only: bool,
}

const MISSES: u32 = 5;

impl Steady {
    fn settle(&mut self, mut found: Vec<Network>, saved_only: bool, keep: Option<&str>) -> Vec<Network> {
        if saved_only != self.saved_only {
            (self.rows, self.saved_only) = (vec![], saved_only);
        }
        for (old, missed) in &mut self.rows {
            match found.iter().position(|n| n.name == old.name) {
                Some(i) => {
                    let mut new = found.remove(i);
                    if new.signal.abs_diff(old.signal) < 9 {
                        new.signal = old.signal; // or the bars flicker
                    }
                    (*old, *missed) = (new, 0);
                }
                None => {
                    old.joined = false;
                    *missed += 1;
                }
            }
        }
        self.rows.retain(|(n, missed)| *missed < MISSES || keep == Some(&n.name));
        self.rows.extend(found.into_iter().map(|n| (n, 0)));
        self.rows.iter().map(|r| r.0.clone()).collect()
    }
}

/// The network in use and how far it reaches. Unlike the list this needs no location permission.
fn current() -> Option<(String, Reach)> {
    let all = NetworkInformation::GetConnectionProfiles().ok()?;
    all.into_iter().filter(|p| p.IsWlanConnectionProfile().unwrap_or(false)).find_map(|p| {
        let reach = match p.GetNetworkConnectivityLevel().ok()?.0 {
            1 => Reach::Local,
            2 => Reach::Portal,
            3 => Reach::Internet,
            _ => return None,
        };
        p.ProfileName().ok().map(|n| n.to_string()).filter(|n| !n.is_empty()).map(|n| (n, reach))
    })
}

// ---- Joining ----

/// How to put the profile back if joining fails.
enum Undo {
    Nothing,
    Delete,
    Restore(String, u32),
}

struct Try {
    serial: u32,
    name: String,
    profile: String,
    since: Instant,
    undo: Undo,
    before: Option<String>,
    /// A first failure. Windows may still try again by itself.
    hint: Option<(u32, Instant)>,
}

fn begin(w: &Wlan, serial: u32, n: &Network, password: Option<Secret>, before: Option<String>) -> Result<Try, Problem> {
    let (profile, undo) = match (&n.profile, &password) {
        (Some(p), None) => (p.clone(), Undo::Nothing),
        (Some(p), Some(new)) => {
            let (old, flags) = w.profile(p, false).map_err(|_| Problem::Denied)?;
            if flags & WLAN_PROFILE_GROUP_POLICY != 0 {
                return Err(Problem::Denied);
            }
            w.save(&with_password(&old, &new.0).ok_or(Problem::Unsupported)?, flags, true)?;
            (p.clone(), Undo::Restore(old, flags))
        }
        (None, new) => {
            w.save(&new_profile(n, new.as_ref().map(|s| s.0.as_str())).ok_or(Problem::Unsupported)?, 0, false)?;
            (n.name.clone(), Undo::Delete)
        }
    };
    let t = Try { serial, name: n.name.clone(), profile, since: Instant::now(), undo, before, hint: None };
    if w.connect(&t.profile) {
        Ok(t)
    } else {
        put_back(w, &t);
        Err(Problem::Range)
    }
}

/// A password that did not work must not stay behind.
fn put_back(w: &Wlan, t: &Try) {
    match &t.undo {
        Undo::Nothing => {}
        Undo::Delete => {
            w.forget(&t.profile);
        }
        Undo::Restore(xml, flags) => {
            let _ = w.save(xml, *flags, true);
        }
    }
}

pub fn worker(rx: Receiver<Net>, tx: Sender<Net>, update: impl Fn(&mut dyn FnMut(&mut State))) {
    let mut wlan: Option<Wlan> = None;
    let mut steady = Steady::default();
    let mut listing = false;
    let mut stopping = false;
    let mut trying: Option<Try> = None;
    // Joined according to Windows' events, which come well before the address and the internet.
    let mut link: Option<(String, Instant)> = None;
    let report = |t: &Try, phase: Phase| {
        update(&mut |s| s.wifi_try = Some(Attempt { serial: t.serial, key: t.name.clone(), phase: phase.clone() }))
    };
    loop {
        let all = radios();
        let wifi = is_on(radio(&all, RadioKind::WiFi));
        let off = wifi == Read::Got(false);
        let real = current().filter(|_| !off);
        if off {
            link = None;
        }
        if trying.as_ref().is_some_and(|t| {
            t.since.elapsed() > Duration::from_millis(1500) && real.as_ref().is_some_and(|r| r.0 == t.profile)
        }) {
            report(&trying.take().unwrap(), Phase::Done); // in case the event never came
        }
        if let Some(t) = &trying {
            let given_up = t.hint.is_some_and(|h| h.1.elapsed() > Duration::from_secs(4));
            if given_up || off || t.since.elapsed() > Duration::from_secs(25) {
                let why = t.hint.map_or(Problem::Slow, |h| judge(h.0));
                fail(wlan.as_ref(), trying.take().unwrap(), why, link.is_some() || real.is_some(), &report);
            }
        }
        let now = real.or_else(|| {
            link.as_ref().map(|(n, at)| {
                (n.clone(), if at.elapsed() > Duration::from_secs(9) { Reach::Local } else { Reach::Internet })
            })
        });
        update(&mut |s| {
            s.wifi = wifi.clone();
            s.network = now.as_ref().map(|n| n.0.clone());
            s.reach = now.as_ref().map_or(Reach::Internet, |n| n.1);
        });
        if stopping && trying.is_none() {
            return;
        }
        if listing && !stopping {
            let mut found = Read::Got(vec![]);
            let mut saved_only = false;
            if off {
                steady = Steady::default();
            } else {
                let near = wlan.as_ref().map(Wlan::list);
                saved_only =
                    near == Some(Err(ERROR_ACCESS_DENIED.0)) || (steady.saved_only && !matches!(near, Some(Ok(_))));
                let list = if saved_only { wlan.as_ref().and_then(Wlan::saved) } else { near.and_then(Result::ok) };
                found = match list {
                    Some(mut l) => {
                        for n in &mut l {
                            n.joined = now.as_ref().is_some_and(|c| Some(&c.0) == n.profile.as_ref());
                        }
                        Read::Got(steady.settle(tidy(l), saved_only, trying.as_ref().map(|t| t.name.as_str())))
                    }
                    // One failed reading is no reason to empty the list.
                    None if !steady.rows.is_empty() => Read::Got(steady.rows.iter().map(|r| r.0.clone()).collect()),
                    None => Read::Missing,
                };
            }
            update(&mut |s| {
                s.networks = found.clone();
                s.saved_only = saved_only;
            });
        }
        let first = match rx.recv_timeout(Duration::from_millis(if trying.is_some() { 500 } else { 2500 })) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        for m in std::iter::once(first).chain(rx.try_iter()) {
            match m {
                Net::Stop => stopping = true,
                Net::Wifi(on) => switch(&all, RadioKind::WiFi, on),
                Net::List => {
                    listing = true;
                    steady = Steady::default();
                    wlan = wlan.or_else(|| Wlan::new(Some(tx.clone())));
                    if let Some(w) = &wlan {
                        w.scan();
                    }
                }
                Net::Join(serial, n, password) => {
                    let Some(w) = &wlan else { continue };
                    if let Some(old) = trying.take() {
                        put_back(w, &old);
                    }
                    let typed = password.is_some();
                    match begin(w, serial, &n, password, now.as_ref().map(|c| c.0.clone())) {
                        Ok(t) => {
                            report(&t, Phase::Busy);
                            trying = Some(t);
                        }
                        Err(p) => {
                            let phase = if p == Problem::Password && typed {
                                Phase::Asks(explain(p))
                            } else {
                                Phase::Failed(explain(p))
                            };
                            update(&mut |s| {
                                s.wifi_try = Some(Attempt { serial, key: n.name.clone(), phase: phase.clone() })
                            });
                        }
                    }
                }
                Net::GiveUp => {
                    if let (Some(w), Some(t)) = (&wlan, trying.take()) {
                        put_back(w, &t);
                        match t.before.as_ref().filter(|b| **b != t.profile) {
                            Some(b) => _ = w.connect(b),
                            None => _ = unsafe { WlanDisconnect(w.handle, &w.card, None) },
                        }
                        update(&mut |s| s.wifi_try = None);
                    }
                }
                Net::Leave => {
                    if let Some(w) = &wlan {
                        unsafe { WlanDisconnect(w.handle, &w.card, None) };
                        link = None;
                    }
                }
                Net::Forget(p) => {
                    if wlan.as_ref().is_some_and(|w| w.forget(&p)) {
                        steady.rows.iter_mut().filter(|r| r.0.profile.as_ref() == Some(&p)).for_each(|r| {
                            r.0.profile = None;
                            r.1 = MISSES; // gone at once if it is not near
                        });
                    } else {
                        update(&mut |s| {
                            s.wifi_try = Some(Attempt {
                                serial: u32::MAX,
                                key: p.clone(),
                                phase: Phase::Failed(explain(Problem::Denied)),
                            })
                        });
                    }
                }
                Net::Told(event, profile, reason) => {
                    let ours = trying.as_ref().is_some_and(|t| t.profile == profile);
                    if event == wlan_notification_acm_disconnected.0 {
                        link = link.filter(|l| l.0 != profile);
                    } else if reason == WLAN_REASON_CODE_SUCCESS {
                        if event == wlan_notification_acm_connection_complete.0 {
                            link = Some((profile, Instant::now()));
                            if ours {
                                report(&trying.take().unwrap(), Phase::Done);
                            }
                        }
                    } else if ours {
                        // The first reason names the cause; the closing event often only says "failed".
                        let t = trying.as_mut().unwrap();
                        let why = t.hint.get_or_insert((reason, Instant::now())).0;
                        if event == wlan_notification_acm_connection_complete.0 {
                            fail(wlan.as_ref(), trying.take().unwrap(), judge(why), link.is_some(), &report);
                        }
                    }
                }
            }
        }
    }
}

/// Undo a failed attempt, go back to the network used before, and say what went wrong.
fn fail(w: Option<&Wlan>, t: Try, why: Problem, connected: bool, report: &dyn Fn(&Try, Phase)) {
    if let Some(w) = w {
        put_back(w, &t);
        if let Some(b) = t.before.as_ref().filter(|b| !connected && **b != t.profile) {
            w.connect(b);
        }
    }
    report(&t, if why == Problem::Password { Phase::Asks(explain(why)) } else { Phase::Failed(explain(why)) });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(name: &str, profile: bool, signal: u32, joined: bool) -> Network {
        Network {
            name: name.into(),
            profile: profile.then(|| name.into()),
            signal,
            secure: true,
            joined,
            ..Default::default()
        }
    }
    fn names(l: &[Network]) -> Vec<&str> {
        l.iter().map(|n| n.name.as_str()).collect()
    }

    #[test]
    fn networks_are_merged_and_sorted() {
        let l = tidy(vec![
            net("Cafe", false, 90, false),
            net("Home", false, 60, false),
            net("", false, 99, false),
            net("Office", true, 30, false),
            net("Home", true, 55, true),
        ]);
        assert_eq!(names(&l), ["Home", "Office", "Cafe"]);
        assert_eq!((l[0].signal, l[0].joined, l[0].profile.as_deref()), (60, true, Some("Home")));
    }

    #[test]
    fn the_list_holds_still() {
        let mut s = Steady::default();
        s.settle(vec![net("A", true, 80, true), net("B", true, 50, false), net("C", false, 40, false)], false, None);
        // C is now the current and strongest one, B was missed, and D is new.
        let l = s.settle(
            vec![net("C", true, 99, true), net("D", false, 95, false), net("A", true, 84, false)],
            false,
            None,
        );
        assert_eq!(names(&l), ["A", "B", "C", "D"]);
        assert_eq!((l[0].signal, l[2].signal, l[2].joined), (80, 99, true), "small changes in signal are ignored");
        for _ in 0..MISSES {
            s.settle(vec![net("A", true, 80, false)], false, Some("D"));
        }
        assert_eq!(
            names(&s.settle(vec![net("A", true, 80, false)], false, Some("D"))),
            ["A", "D"],
            "gone, except the one being joined"
        );
        assert_eq!(
            names(&s.settle(vec![net("Z", true, 0, false)], true, None)),
            ["Z"],
            "another kind of list starts over"
        );
    }

    #[test]
    fn passwords_are_checked_before_they_are_sent() {
        assert!(
            valid_password("12345678") && valid_password("with spaces & <signs>") && valid_password(&"aF".repeat(32))
        );
        assert!(
            !valid_password("1234567")
                && !valid_password(&"z".repeat(64))
                && !valid_password("пароль12")
                && !valid_password("")
        );
    }

    #[test]
    fn profiles_carry_awkward_names_and_passwords() {
        let n = Network { ssid: "R&D <5G>".into(), auth: Auth::Wpa2, ..net("R&D <5G>", false, 50, false) };
        let x = new_profile(&n, Some("a<b>&\"c'd")).unwrap();
        assert!(
            x.contains("<name>R&amp;D &lt;5G&gt;</name>")
                && x.contains("<hex>522644203C35473E</hex>")
                && x.contains("WPA2PSK")
                && x.contains("passPhrase")
        );
        assert_eq!(password_in(&x).as_deref(), Some("a<b>&\"c'd"));
        assert!(new_profile(&n, None).is_none(), "a password is needed");
        let open = new_profile(&Network { auth: Auth::Open, ..n.clone() }, None).unwrap();
        assert!(!open.contains("sharedKey") && open.contains(">manual<"));
        assert!(new_profile(&Network { auth: Auth::Other, ..n }, Some("12345678")).is_none());
    }

    #[test]
    fn a_new_password_replaces_only_the_password() {
        let old = "<P><name>X</name><security><a/><sharedKey><keyType>passPhrase</keyType><protected>true</protected><keyMaterial>01AB</keyMaterial></sharedKey><b/></security></P>";
        assert_eq!(password_in(old), None, "encrypted");
        let new = with_password(old, "new&pass1").unwrap();
        assert!(
            new.starts_with("<P><name>X</name><security><a/><sharedKey>")
                && new.ends_with("</sharedKey><b/></security></P>")
        );
        assert_eq!(password_in(&new).as_deref(), Some("new&pass1"));
        assert!(with_password("<P/>", "12345678").is_none());
    }

    #[test]
    fn reasons_become_plain_words() {
        assert_eq!(judge(WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED), Problem::Password);
        assert_eq!(judge(WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE), Problem::Range);
        assert_eq!(judge(WLAN_REASON_CODE_ASSOCIATION_FAILURE), Problem::Refused);
        let other = explain(judge(WLAN_REASON_CODE_USER_CANCELLED));
        assert!(!other.is_empty() && !other.ends_with('.'), "{other}");
        assert!(!format!("{:?}", Net::Join(1, net("A", false, 1, false), Some(Secret("hunter22".into()))))
            .contains("hunter22"));
    }

    /// Counts only; prints no names and no passwords. Changes nothing:
    /// cargo test wifi_answers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn wifi_answers() {
        let w = Wlan::new(None).unwrap();
        let saved = w.saved().unwrap();
        println!("saved {} list {:?} reach {:?}", saved.len(), w.list().map(|l| l.len()), current().map(|c| c.1));
        let locked = saved.iter().filter_map(|n| w.profile(&n.name, false).ok()).collect::<Vec<_>>();
        println!(
            "readable {} with a key {} policy {} user {}",
            locked.len(),
            locked.iter().filter(|p| with_password(&p.0, "12345678").is_some()).count(),
            locked.iter().filter(|p| p.1 & 1 != 0).count(),
            locked.iter().filter(|p| p.1 & 2 != 0).count()
        );
        if let Some((name, _)) = current() {
            println!(
                "current network's password: {}",
                match saved_password(&name) {
                    Ok(p) => format!("readable, {}", if valid_password(&p.0) { "valid" } else { "odd" }),
                    Err(e) => e.into(),
                }
            );
        }
    }
}
