//! Bluetooth devices: listing, connecting, disconnecting, pairing and removing.
//!
//! Windows has no general way to connect a paired device. Headphones and speakers take the same
//! request its own panel sends to their audio driver; mice, keyboards and pens connect by
//! themselves when they are used.

use crate::system::controls::{is_on, radio, radios, switch, Attempt, Phase, Read, State};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, GUID, HSTRING};
use windows::Devices::Bluetooth::*;
use windows::Devices::Enumeration::*;
use windows::Devices::Radios::RadioKind;
use windows::Foundation::{Deferral, IPropertyValue, TypedEventHandler};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_ContainerId;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Variant::VT_CLSID;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Other,
    Audio,
    Computer,
    Phone,
    Keyboard,
    Mouse,
    Gamepad,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub connected: bool,
    pub paired: bool,
    /// Has an audio driver to ask, so it can be connected and disconnected from here.
    pub audio: bool,
}

/// What a device being paired wants to know.
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// Does it show the same number?
    Same(String),
    /// Type this on the device.
    Show(String),
    /// Type the code the device shows, or that came with it.
    Code,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Bt {
    Power(bool),
    Search,
    Connect(u32, String, bool),
    Pair(u32, String),
    /// The answer to a question; `None` is no.
    Answer(Option<String>),
    Remove(String),
    Found(Device),
    Gone(String),
    Asked(Question),
    Paired(std::result::Result<(), String>),
    Stop,
}

fn kind_of(class: BluetoothMajorClass, minor: BluetoothMinorClass) -> Kind {
    match class {
        BluetoothMajorClass::AudioVideo => Kind::Audio,
        BluetoothMajorClass::Computer => Kind::Computer,
        BluetoothMajorClass::Phone => Kind::Phone,
        BluetoothMajorClass::Peripheral => match minor {
            BluetoothMinorClass::PeripheralJoystick | BluetoothMinorClass::PeripheralGamepad => Kind::Gamepad,
            // The two top bits: 1 keyboard, 2 pointer, 3 both.
            BluetoothMinorClass(m) if m & 0x10 != 0 => Kind::Keyboard,
            BluetoothMinorClass(m) if m & 0x20 != 0 => Kind::Mouse,
            _ => Kind::Other,
        },
        _ => Kind::Other,
    }
}

/// An open device; asking it for its state is cheap.
enum Handle {
    Classic(BluetoothDevice),
    Low(BluetoothLEDevice),
}

impl Handle {
    fn open(id: &str) -> Result<Handle> {
        let h = HSTRING::from(id);
        if id.contains("BluetoothLE") {
            BluetoothLEDevice::FromIdAsync(&h)?.get().map(Handle::Low)
        } else {
            BluetoothDevice::FromIdAsync(&h)?.get().map(Handle::Classic)
        }
    }
    fn connected(&self) -> bool {
        match self {
            Handle::Classic(d) => d.ConnectionStatus(),
            Handle::Low(d) => d.ConnectionStatus(),
        }
        .is_ok_and(|s| s == BluetoothConnectionStatus::Connected)
    }
    fn address(&self) -> u64 {
        match self {
            Handle::Classic(d) => d.BluetoothAddress(),
            Handle::Low(d) => d.BluetoothAddress(),
        }
        .unwrap_or(0)
    }
    fn kind(&self) -> Kind {
        match self {
            Handle::Classic(d) => {
                d.ClassOfDevice().and_then(|c| Ok(kind_of(c.MajorClass()?, c.MinorClass()?))).unwrap_or_default()
            }
            Handle::Low(d) => match d.Appearance().and_then(|a| a.RawValue()).unwrap_or(0) {
                961 => Kind::Keyboard,
                962 => Kind::Mouse,
                963 | 964 => Kind::Gamepad,
                r => match r >> 6 {
                    1 => Kind::Phone,
                    2 => Kind::Computer,
                    33 | 37 => Kind::Audio,
                    _ => Kind::Other,
                },
            },
        }
    }
}

const CONTAINER: &str = "System.Devices.Aep.ContainerId";

struct Known {
    handle: Handle,
    device: Device,
    address: u64,
    container: Option<GUID>,
}

/// Paired devices, each once: some are paired both ways, classic and low energy.
fn paired(known: &mut HashMap<String, Known>) -> Vec<Device> {
    let extra: windows_collections::IIterable<HSTRING> = vec![HSTRING::from(CONTAINER)].into();
    let find = |filter: Result<HSTRING>| {
        filter
            .and_then(|f| DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&f, &extra))
            .and_then(|a| a.get())
            .map(|l| l.into_iter().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut all = find(BluetoothDevice::GetDeviceSelectorFromPairingState(true));
    all.extend(find(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)));
    let mut ids = vec![];
    for i in &all {
        let (Ok(id), Ok(name)) = (i.Id(), i.Name()) else { continue };
        let (id, name) = (id.to_string(), name.to_string());
        if name.is_empty() {
            continue;
        }
        if !known.contains_key(&id) {
            let Ok(handle) = Handle::open(&id) else { continue };
            let container = i
                .Properties()
                .and_then(|p| p.Lookup(&HSTRING::from(CONTAINER)))
                .and_then(|v| v.cast::<IPropertyValue>())
                .and_then(|v| v.GetGuid())
                .ok();
            let audio = container.is_some_and(|c| !drivers(c).is_empty());
            let mut kind = handle.kind();
            if audio && kind == Kind::Other {
                kind = Kind::Audio;
            }
            let device = Device { id: id.clone(), name: name.clone(), kind, paired: true, audio, connected: false };
            known.insert(id.clone(), Known { address: handle.address(), handle, device, container });
        }
        let k = known.get_mut(&id).unwrap();
        k.device.name = name;
        k.device.connected = k.handle.connected();
        ids.push(id);
    }
    known.retain(|id, _| ids.contains(id));
    let mut out: Vec<(u64, Device)> = vec![];
    for id in &ids {
        let k = &known[id];
        match out.iter_mut().find(|o| o.0 == k.address && o.0 != 0) {
            Some(o) => o.1.connected |= k.device.connected,
            None => out.push((k.address, k.device.clone())),
        }
    }
    out.into_iter().map(|o| o.1).collect()
}

/// Same places as before; new ones after them, connected first.
pub fn settle(old: &[Device], mut new: Vec<Device>) -> Vec<Device> {
    let place = |d: &Device| old.iter().position(|o| o.id == d.id).unwrap_or(usize::MAX);
    new.sort_by_key(|d| (place(d), !d.connected, d.name.to_lowercase()));
    new
}

// ---- Connecting audio devices ----

/// The audio drivers of a device, on whichever of its endpoints they sit.
fn drivers(container: GUID) -> Vec<IKsControl> {
    unsafe {
        let Ok(all) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return vec![];
        };
        let Ok(list) = all.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL)) else { return vec![] };
        (0..list.GetCount().unwrap_or(0))
            .filter_map(|n| {
                let d = list.Item(n).ok()?;
                let v = d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_Device_ContainerId).ok()?;
                if v.vt() != VT_CLSID || *v.Anonymous.Anonymous.Anonymous.puuid != container {
                    return None;
                }
                let id = d
                    .Activate::<IDeviceTopology>(CLSCTX_ALL, None)
                    .ok()?
                    .GetConnector(0)
                    .ok()?
                    .GetDeviceIdConnectedTo()
                    .ok()?;
                let driver = all.GetDevice(id).ok();
                CoTaskMemFree(Some(id.0 as *const _));
                driver?.Activate::<IKsControl>(CLSCTX_ALL, None).ok()
            })
            .collect()
    }
}

/// KSPROPSETID_BtAudio: 0 asks the driver to connect once, 1 to disconnect.
fn ask_driver(k: &IKsControl, connect: bool) -> Result<()> {
    let p = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d),
                Id: !connect as u32,
                Flags: 1,
            },
        },
    };
    let mut n = 0;
    unsafe { k.KsProperty(&p, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut n) }
}

// ---- Finding and pairing ----

struct Search {
    watcher: DeviceWatcher,
    since: Instant,
}

impl Search {
    fn start(tx: &Sender<Bt>) -> Result<Search> {
        let filter = "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#False";
        let none: windows_collections::IIterable<HSTRING> = Vec::<HSTRING>::new().into();
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &filter.into(),
            &none,
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let t = tx.clone();
        watcher.Added(&TypedEventHandler::new(move |_, i: windows::core::Ref<DeviceInformation>| {
            if let Some(i) = i.as_ref() {
                let (id, name) = (i.Id()?.to_string(), i.Name()?.to_string());
                if !name.trim().is_empty() {
                    let _ = t.send(Bt::Found(Device { id, name, ..Default::default() }));
                }
            }
            Ok(())
        }))?;
        // Without a listener here Windows reports nothing after the first round.
        watcher.Updated(&TypedEventHandler::new(|_, _: windows::core::Ref<DeviceInformationUpdate>| Ok(())))?;
        let t = tx.clone();
        watcher.Removed(&TypedEventHandler::new(move |_, i: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(i) = i.as_ref() {
                let _ = t.send(Bt::Gone(i.Id()?.to_string()));
            }
            Ok(())
        }))?;
        watcher.Start()?;
        Ok(Search { watcher, since: Instant::now() })
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        let _ = self.watcher.Stop();
    }
}

type Waiting = Arc<Mutex<Option<(DevicePairingRequestedEventArgs, Deferral)>>>;

fn pair(id: String, tx: Sender<Bt>, waiting: Waiting) {
    std::thread::spawn(move || {
        let ran = (|| -> Result<DevicePairingResultStatus> {
            let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))?.get()?;
            let custom = info.Pairing()?.Custom()?;
            let t = tx.clone();
            let token = custom.PairingRequested(&TypedEventHandler::new(
                move |_, a: windows::core::Ref<DevicePairingRequestedEventArgs>| {
                    let Some(a) = a.as_ref() else { return Ok(()) };
                    let pin = a.Pin().map(|p| p.to_string()).unwrap_or_default();
                    let question = match a.PairingKind()? {
                        DevicePairingKinds::ConfirmPinMatch => Question::Same(pin),
                        DevicePairingKinds::ProvidePin => Question::Code,
                        DevicePairingKinds::DisplayPin => {
                            a.Accept()?;
                            let _ = t.send(Bt::Asked(Question::Show(pin)));
                            return Ok(());
                        }
                        // The user chose this device by clicking it, which is the consent asked for.
                        _ => return a.Accept(),
                    };
                    *waiting.lock().unwrap() = Some((a.clone(), a.GetDeferral()?));
                    let _ = t.send(Bt::Asked(question));
                    Ok(())
                },
            ))?;
            let kinds = DevicePairingKinds::ConfirmOnly
                | DevicePairingKinds::ConfirmPinMatch
                | DevicePairingKinds::ProvidePin
                | DevicePairingKinds::DisplayPin;
            let status = custom.PairAsync(kinds)?.get()?.Status()?;
            let _ = custom.RemovePairingRequested(token);
            Ok(status)
        })();
        let _ = tx.send(Bt::Paired(match ran {
            Ok(DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired) => Ok(()),
            Ok(s) => Err(explain(s).into()),
            Err(_) => Err("Could not pair. Is it still in pairing mode?".into()),
        }));
    });
}

fn explain(s: DevicePairingResultStatus) -> &'static str {
    match s {
        DevicePairingResultStatus::ConnectionRejected | DevicePairingResultStatus::AuthenticationNotAllowed => {
            "The device refused"
        }
        DevicePairingResultStatus::AuthenticationTimeout => "The device took too long to answer",
        DevicePairingResultStatus::AuthenticationFailure | DevicePairingResultStatus::InvalidCeremonyData => {
            "The code did not match"
        }
        DevicePairingResultStatus::RejectedByHandler | DevicePairingResultStatus::PairingCanceled => {
            "Pairing was cancelled"
        }
        DevicePairingResultStatus::TooManyConnections => "The device is connected to too many others",
        DevicePairingResultStatus::AccessDenied => "Windows did not allow this",
        DevicePairingResultStatus::OperationAlreadyInProgress => "Windows is still busy with this device",
        _ => "Could not pair. Is it still in pairing mode?",
    }
}

const SEARCH: Duration = Duration::from_secs(40);

pub fn worker(rx: Receiver<Bt>, tx: Sender<Bt>, update: impl Fn(&mut dyn FnMut(&mut State))) {
    let mut known = HashMap::new();
    let mut mine: Vec<Device> = vec![];
    let mut found: Vec<Device> = vec![];
    let mut search: Option<Search> = None;
    // Connecting or disconnecting: attempt, device, wanted state, since.
    let mut trying: Option<(u32, String, bool, Instant)> = None;
    let mut pairing: Option<(u32, String)> = None;
    let waiting: Waiting = Default::default();
    let answer = |yes: Option<String>, code: bool| {
        if let Some((args, deferral)) = waiting.lock().unwrap().take() {
            if let Some(pin) = yes {
                let _ = if code { args.AcceptWithPin(&HSTRING::from(pin)) } else { args.Accept() };
            }
            let _ = deferral.Complete();
        }
    };
    let mut coded = false;
    let report = |serial: u32, key: &str, phase: Phase| {
        update(&mut |s| s.bt_try = Some(Attempt { serial, key: key.into(), phase: phase.clone() }))
    };
    let mut quiet = 0; // passes since the devices were last looked up
    loop {
        let all = radios();
        let power = is_on(radio(&all, RadioKind::Bluetooth));
        if power != Read::Got(true) {
            (mine, found, search) = (vec![], vec![], None);
            known.clear();
            quiet = 0;
        } else if quiet == 0 || trying.is_some() {
            mine = settle(&mine, paired(&mut known));
        }
        quiet = (quiet + 1) % 2;
        if search.as_ref().is_some_and(|s| s.since.elapsed() > SEARCH) && pairing.is_none() {
            search = None;
        }
        if let Some((serial, id, want, since)) = &trying {
            let now = mine.iter().find(|d| d.id == *id).is_some_and(|d| d.connected);
            if now == *want {
                report(*serial, id, Phase::Done);
                trying = None;
            } else if since.elapsed() > Duration::from_secs(12) {
                report(
                    *serial,
                    id,
                    Phase::Failed(
                        if *want { "Could not connect. Is it on and nearby?" } else { "Could not disconnect" }.into(),
                    ),
                );
                trying = None;
            }
        }
        update(&mut |s| {
            s.bluetooth = power.clone();
            s.devices = Read::Got(mine.iter().chain(&found).cloned().collect());
            s.searching = search.is_some();
        });
        let first = match rx.recv_timeout(Duration::from_millis(if trying.is_some() { 500 } else { 2000 })) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        for m in std::iter::once(first).chain(rx.try_iter()) {
            match m {
                Bt::Stop => {
                    answer(None, false);
                    return;
                }
                Bt::Power(on) => switch(&all, RadioKind::Bluetooth, on),
                Bt::Search => {
                    found.clear();
                    search = Search::start(&tx).ok();
                }
                Bt::Connect(serial, id, on) => {
                    let asked = known
                        .get(&id)
                        .and_then(|k| k.container)
                        .map(drivers)
                        .unwrap_or_default()
                        .iter()
                        .filter(|d| ask_driver(d, on).is_ok())
                        .count();
                    if asked > 0 {
                        report(serial, &id, Phase::Busy);
                        trying = Some((serial, id, on, Instant::now()));
                    } else {
                        report(serial, &id, Phase::Failed("Turn the device on to connect it".into()));
                    }
                }
                Bt::Pair(serial, id) => {
                    report(serial, &id, Phase::Busy);
                    pairing = Some((serial, id.clone()));
                    pair(id, tx.clone(), waiting.clone());
                }
                Bt::Asked(q) => {
                    coded = q == Question::Code;
                    update(&mut |s| s.question = Some(q.clone()));
                }
                Bt::Answer(a) => {
                    answer(a, coded);
                    update(&mut |s| s.question = None);
                }
                Bt::Paired(how) => {
                    waiting.lock().unwrap().take();
                    update(&mut |s| s.question = None);
                    if let Some((serial, id)) = pairing.take() {
                        if how.is_ok() {
                            // Keep its row where it is: it becomes a paired device in place.
                            found.retain(|d| d.id != id);
                            mine = settle(&mine, paired(&mut known));
                            update(&mut |s| s.devices = Read::Got(mine.iter().chain(&found).cloned().collect()));
                        }
                        report(serial, &id, how.map_or_else(Phase::Failed, |_| Phase::Done));
                    }
                }
                Bt::Remove(id) => {
                    let done = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))
                        .and_then(|a| a.get())
                        .and_then(|i| i.Pairing()?.UnpairAsync()?.get()?.Status());
                    if done.is_ok_and(|s| {
                        matches!(
                            s,
                            DeviceUnpairingResultStatus::Unpaired | DeviceUnpairingResultStatus::AlreadyUnpaired
                        )
                    }) {
                        mine.retain(|d| d.id != id);
                        known.remove(&id);
                    } else {
                        report(u32::MAX, &id, Phase::Failed("Windows could not remove it".into()));
                    }
                }
                Bt::Found(d) => {
                    if search.is_some() && !mine.iter().chain(&found).any(|o| o.id == d.id || o.name == d.name) {
                        found.push(d);
                    }
                }
                Bt::Gone(id) => {
                    if pairing.as_ref().is_none_or(|p| p.1 != id) {
                        found.retain(|d| d.id != id);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, connected: bool) -> Device {
        Device { id: name.into(), name: name.into(), connected, paired: true, ..Default::default() }
    }

    #[test]
    fn devices_keep_their_places() {
        let names = |l: &[Device]| l.iter().map(|d| d.name.clone()).collect::<Vec<_>>().join(" ");
        let first = settle(&[], vec![dev("mouse", false), dev("Buds", true), dev("Keys", false)]);
        assert_eq!(names(&first), "Buds Keys mouse");
        let next = settle(
            &first,
            vec![dev("mouse", true), dev("Keys", false), dev("Buds", false), dev("Pen", false), dev("Car", true)],
        );
        assert_eq!(names(&next), "Buds Keys mouse Car Pen");
    }

    #[test]
    fn kinds_come_from_the_class() {
        assert_eq!(kind_of(BluetoothMajorClass::AudioVideo, BluetoothMinorClass(6)), Kind::Audio);
        assert_eq!(kind_of(BluetoothMajorClass::Peripheral, BluetoothMinorClass(0x10)), Kind::Keyboard);
        assert_eq!(kind_of(BluetoothMajorClass::Peripheral, BluetoothMinorClass(0x20)), Kind::Mouse);
    }

    /// Counts only. Connects, disconnects and pairs nothing:
    /// cargo test bluetooth_answers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bluetooth_answers() {
        unsafe {
            let _ =
                windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut known = HashMap::new();
        let t = Instant::now();
        let l = paired(&mut known);
        println!(
            "{} paired in {:?}: {:?}",
            l.len(),
            t.elapsed(),
            l.iter().map(|d| (d.kind, d.connected, d.audio)).collect::<Vec<_>>()
        );
        println!(
            "containers {:?}, audio drivers {:?}",
            known.values().filter(|k| k.container.is_some()).count(),
            known.values().filter_map(|k| k.container).map(|c| drivers(c).len()).collect::<Vec<_>>()
        );
        let t = Instant::now();
        paired(&mut known);
        println!("again in {:?}", t.elapsed());
        let (tx, _rx) = std::sync::mpsc::channel();
        println!("search can start: {:?}", Search::start(&tx).map(|_| ()));
    }
}
