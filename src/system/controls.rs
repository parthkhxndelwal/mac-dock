//! What Quick Settings shows and changes: sound, brightness, radios and networks.
//!
//! Everything here runs on worker threads that live only while the panel is open.

use crate::system::bluetooth::{Bt, Device, Question};
use crate::system::tray::{Tray, TrayIcon};
use crate::system::wifi::{Net, Network, Reach};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{w, Result, BSTR, PCWSTR};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;

/// A setting on its way, one Windows would not tell us, or its value. Only the last is ever
/// drawn as a state.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Read<T> {
    #[default]
    Waiting,
    Missing,
    Got(T),
}

impl<T> Read<T> {
    pub fn got(&self) -> Option<&T> {
        if let Read::Got(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

impl<T> From<Option<T>> for Read<T> {
    fn from(o: Option<T>) -> Self {
        o.map_or(Read::Missing, Read::Got)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Busy,
    Done,
    /// It needs a password, or another one. Says why.
    Asks(String),
    Failed(String),
}

/// The last thing the user tried with a network or device.
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    /// Counts up, so an old answer is never taken for a new one.
    pub serial: u32,
    pub key: String,
    pub phase: Phase,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub wifi: Read<bool>,
    pub network: Option<String>,
    pub reach: Reach,
    pub networks: Read<Vec<Network>>,
    /// Windows would not list nearby networks (location is off), so these are the saved ones.
    pub saved_only: bool,
    pub wifi_try: Option<Attempt>,
    pub bluetooth: Read<bool>,
    pub devices: Read<Vec<Device>>,
    pub searching: bool,
    pub bt_try: Option<Attempt>,
    pub question: Option<Question>,
    pub brightness: Read<u8>,
    pub volume: Read<(u8, bool)>, // percent, muted
    pub output: Option<String>,
    pub battery: Option<(u8, bool)>, // percent, plugged in
    pub tray: Read<Arc<Vec<TrayIcon>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    Volume(u8),
    Mute(bool),
}

/// Dropping this stops the workers. A network being joined is still seen through.
pub struct Workers {
    pub sound: Sender<Sound>,
    pub light: Sender<u8>,
    pub net: Sender<Net>,
    pub bt: Sender<Bt>,
    pub tray: Sender<Tray>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        let _ = self.net.send(Net::Stop);
        let _ = self.bt.send(Bt::Stop);
    }
}

pub type Shared = Arc<Mutex<State>>;

/// `icon_px`: how large the pictures of tray icons should be.
pub fn start(state: Shared, icon_px: usize, changed: impl Fn() + Send + Clone + 'static) -> Workers {
    let (sound, a) = channel();
    let (light, b) = channel();
    let (net, c) = channel();
    let (bt, d) = channel();
    let (tray, e) = channel();
    let update = move |f: &mut dyn FnMut(&mut State)| {
        let mut s = state.lock().unwrap();
        let before = s.clone();
        f(&mut s);
        let same = *s == before;
        drop(s);
        if !same {
            changed();
        }
    };
    let (u1, u2, u3, u4) = (update.clone(), update.clone(), update.clone(), update.clone());
    let (net_tx, bt_tx) = (net.clone(), bt.clone());
    let com = || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    };
    std::thread::spawn(move || {
        com();
        sound_worker(a, u1);
    });
    std::thread::spawn(move || {
        com();
        light_worker(b, u2);
    });
    std::thread::spawn(move || {
        com();
        crate::system::wifi::worker(c, net_tx, update);
    });
    std::thread::spawn(move || {
        com();
        crate::system::bluetooth::worker(d, bt_tx, u3);
    });
    std::thread::spawn(move || crate::system::tray::worker(e, icon_px, u4));
    Workers { sound, light, net, bt, tray }
}

/// The last of a burst: dragging a slider sends values faster than some hardware takes them.
fn latest<T>(first: T, rx: &Receiver<T>) -> T {
    rx.try_iter().last().unwrap_or(first)
}

// ---- Sound, and other things that are instant to read ----

struct Speaker {
    id: String,
    name: Option<String>,
    volume: IAudioEndpointVolume,
}

fn speaker(all: &IMMDeviceEnumerator) -> Result<IMMDevice> {
    unsafe { all.GetDefaultAudioEndpoint(eRender, eMultimedia) }
}

unsafe fn id_of(d: &IMMDevice) -> Result<String> {
    Ok(crate::system::apps::take(d.GetId()?))
}

impl Speaker {
    fn new(d: &IMMDevice) -> Result<Self> {
        unsafe {
            let name = d
                .OpenPropertyStore(STGM_READ)
                .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .ok();
            Ok(Speaker { id: id_of(d)?, name: name.filter(|n| !n.is_empty()), volume: d.Activate(CLSCTX_ALL, None)? })
        }
    }

    fn read(&self) -> Result<(u8, bool)> {
        unsafe {
            Ok(((self.volume.GetMasterVolumeLevelScalar()? * 100.0).round() as u8, self.volume.GetMute()?.as_bool()))
        }
    }

    fn set(&self, s: &Sound) -> Result<()> {
        unsafe {
            match s {
                Sound::Volume(v) => {
                    self.volume.SetMasterVolumeLevelScalar(*v as f32 / 100.0, std::ptr::null())?;
                    // Turning it up is how people unmute.
                    if *v > 0 && self.volume.GetMute()?.as_bool() {
                        self.volume.SetMute(false, std::ptr::null())?;
                    }
                    Ok(())
                }
                Sound::Mute(m) => self.volume.SetMute(*m, std::ptr::null()),
            }
        }
    }
}

/// Percent, and whether it is plugged in. `None` without a battery.
fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    (s.BatteryLifePercent <= 100 && s.BatteryFlag & 128 == 0).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

fn sound_worker(rx: Receiver<Sound>, update: impl Fn(&mut dyn FnMut(&mut State))) {
    let all: Result<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
    let mut current: Option<Speaker> = None;
    loop {
        // Follow the default device: headphones come and go.
        let device = all.as_ref().ok().and_then(|a| speaker(a).ok());
        let id = device.as_ref().and_then(|d| unsafe { id_of(d) }.ok());
        if id != current.as_ref().map(|c| c.id.clone()) {
            current = device.as_ref().and_then(|d| Speaker::new(d).ok());
        }
        let volume = Read::from(current.as_ref().and_then(|s| s.read().ok()));
        let output = current.as_ref().and_then(|s| s.name.clone());
        let battery = battery();
        update(&mut |s| {
            s.volume = volume.clone();
            s.output = output.clone();
            s.battery = battery;
        });
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(first) => {
                if let Some(c) = &current {
                    let _ = c.set(&latest(first, &rx));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

// ---- Brightness of the built-in screen, through WMI ----

struct Backlight {
    wmi: IWbemServices,
}

impl Backlight {
    fn new() -> Result<Self> {
        unsafe {
            let l: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let wmi = l.ConnectServer(&BSTR::from("root\\wmi"), &none, &none, &none, 0, &none, None)?;
            CoSetProxyBlanket(
                &wmi,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            Ok(Backlight { wmi })
        }
    }

    fn first(&self, query: &str) -> Result<IWbemClassObject> {
        unsafe {
            let e = self.wmi.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            let _ = CoSetProxyBlanket(
                &e,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            );
            let (mut row, mut n) = ([None], 0);
            e.Next(4000, &mut row, &mut n).ok()?;
            row[0].take().ok_or_else(|| E_FAIL.into())
        }
    }

    fn value(o: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
        let mut v = VARIANT::default();
        unsafe { o.Get(name, 0, &mut v, None, None)? };
        Ok(v)
    }

    fn read(&self) -> Result<u8> {
        let o = self.first("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE")?;
        let v = Self::value(&o, w!("CurrentBrightness"))?;
        Ok(u32::try_from(&v)?.min(100) as u8)
    }

    fn set(&self, percent: u8) -> Result<()> {
        unsafe {
            let class = BSTR::from("WmiMonitorBrightnessMethods");
            let method = BSTR::from("WmiSetBrightness");
            let target = self.first("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE")?;
            let path = BSTR::try_from(&Self::value(&target, w!("__PATH"))?)?;
            let mut o = None;
            self.wmi.GetObject(&class, WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut o), None)?;
            let mut input = None;
            o.ok_or(E_FAIL)?.GetMethod(w!("WmiSetBrightness"), 0, &mut input, std::ptr::null_mut())?;
            let args = input.ok_or(E_FAIL)?.SpawnInstance(0)?;
            args.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            args.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
            self.wmi.ExecMethod(&path, &method, WBEM_FLAG_RETURN_WBEM_COMPLETE, None, &args, None, None)
        }
    }
}

fn light_worker(rx: Receiver<u8>, update: impl Fn(&mut dyn FnMut(&mut State))) {
    let screen = Backlight::new().ok();
    loop {
        let level = Read::from(screen.as_ref().and_then(|b| b.read().ok()));
        update(&mut |s| s.brightness = level.clone());
        let wait = if level == Read::Missing { Duration::from_secs(5) } else { Duration::from_millis(900) };
        match rx.recv_timeout(wait) {
            Ok(first) => {
                if let Some(b) = &screen {
                    let _ = b.set(latest(first, &rx));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

// ---- Radios ----

pub fn radios() -> Vec<Radio> {
    Radio::GetRadiosAsync().and_then(|a| a.get()).map(|v| v.into_iter().collect()).unwrap_or_default()
}

pub fn radio(all: &[Radio], kind: RadioKind) -> Option<&Radio> {
    all.iter().find(|r| r.Kind().is_ok_and(|k| k == kind))
}

pub fn is_on(r: Option<&Radio>) -> Read<bool> {
    match r.and_then(|r| r.State().ok()) {
        Some(RadioState::On) => Read::Got(true),
        Some(RadioState::Off) => Read::Got(false),
        _ => Read::Missing, // no such radio, or switched off in hardware
    }
}

pub fn switch(all: &[Radio], kind: RadioKind, on: bool) {
    let allowed = Radio::RequestAccessAsync().and_then(|a| a.get()).is_ok_and(|a| a == RadioAccessStatus::Allowed);
    if let Some(r) = radio(all, kind).filter(|_| allowed) {
        let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.get());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn only_the_last_of_a_burst_is_applied() {
        let (tx, rx) = channel();
        (1..=5).for_each(|n| tx.send(n).unwrap());
        assert_eq!(latest(0, &rx), 5);
        assert_eq!(latest(7, &rx), 7);
    }

    /// Reads the real controls and prints no names. Writes back only the values it just read:
    /// cargo test controls_answer -- --ignored --nocapture
    #[test]
    #[ignore]
    fn controls_answer() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let all: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        let s = Speaker::new(&speaker(&all).unwrap()).unwrap();
        let exact = unsafe { s.volume.GetMasterVolumeLevelScalar() }.unwrap();
        println!("volume {:?} named={} write-back={:?}", s.read(), s.name.is_some(), unsafe {
            s.volume.SetMasterVolumeLevelScalar(exact, std::ptr::null())
        });
        println!("volume after {:?}", s.read());
        match Backlight::new() {
            Ok(b) => {
                let t = Instant::now();
                let v = b.read();
                println!("brightness {v:?} in {:?}", t.elapsed());
                if let Ok(v) = v {
                    let t = Instant::now();
                    println!("brightness write-back={:?} in {:?}, after {:?}", b.set(v), t.elapsed(), b.read());
                }
            }
            Err(e) => println!("no wmi: {e}"),
        }
        let t = Instant::now();
        let r = radios();
        println!(
            "wifi {:?} bluetooth {:?} in {:?}",
            is_on(radio(&r, RadioKind::WiFi)),
            is_on(radio(&r, RadioKind::Bluetooth)),
            t.elapsed()
        );
        println!("battery {:?}", battery());
    }
}
