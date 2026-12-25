//! What is playing, from Windows' own media controls (the ones behind the volume flyout).

use crate::ui::icons::{self, Tile};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::Result;
use windows::Graphics::Imaging::*;
use windows::Media::Control::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

/// Times are in Windows' 100 ns ticks.
const SECOND: i64 = 10_000_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub position: i64,
    pub length: i64,
    pub updated: i64,
    pub rate: f64,
}

#[derive(Clone)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// App id of the player.
    pub app: String,
    pub playing: bool,
    pub time: Timeline,
    pub art: Option<Arc<Tile>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Previous,
    Toggle,
    Next,
}

pub static LATEST: Mutex<Option<Track>> = Mutex::new(None);

pub fn now() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

impl Timeline {
    /// Share played, 0..=1. Players report their position only now and then, so work out where
    /// it must be by now. `None` when there is no length, as in live streams.
    pub fn progress(&self, playing: bool, now: i64) -> Option<f32> {
        if self.length <= 0 {
            return None;
        }
        // Some players never say when they reported; then trust the position as it is.
        let since = if playing && self.updated > 0 { (now - self.updated).max(0) } else { 0 };
        let at = self.position as f64 + since as f64 * self.rate;
        Some((at / self.length as f64).clamp(0.0, 1.0) as f32)
    }
}

impl Track {
    fn same(&self, o: &Track) -> bool {
        // An unchanged track re-reported with a later position needs no repaint of its own.
        let t = now();
        let drift = match (self.time.progress(self.playing, t), o.time.progress(o.playing, t)) {
            (Some(a), Some(b)) => (a - b).abs() as f64 * self.time.length as f64 > 1.5 * SECOND as f64,
            (a, b) => a != b,
        };
        let art = |t: &Track| t.art.as_ref().map(Arc::as_ptr);
        self.title == o.title
            && self.artist == o.artist
            && self.app == o.app
            && self.playing == o.playing
            && self.time.length == o.time.length
            && !drift
            && art(self) == art(o)
    }
}

type Session = GlobalSystemMediaTransportControlsSession;

/// Album art, cropped to a rounded square of `size` pixels.
fn art(p: &GlobalSystemMediaTransportControlsSessionMediaProperties, size: usize) -> Result<Tile> {
    let stream = p.Thumbnail()?.OpenReadAsync()?.get()?;
    let d = BitmapDecoder::CreateAsync(&stream)?.get()?;
    let (w, h) = (d.PixelWidth()?.max(1), d.PixelHeight()?.max(1));
    let k = size as f64 / w.min(h) as f64;
    let (sw, sh) = (((w as f64 * k).round() as u32).max(size as u32), ((h as f64 * k).round() as u32).max(size as u32));
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(sw)?;
    t.SetScaledHeight(sh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    t.SetBounds(BitmapBounds {
        X: (sw - size as u32) / 2,
        Y: (sh - size as u32) / 2,
        Width: size as u32,
        Height: size as u32,
    })?;
    let px = d
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &t,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .get()?;
    let px = px.DetachPixelData()?.to_vec();
    if px.len() != size * size * 4 {
        return Err(windows::Win32::Foundation::E_FAIL.into());
    }
    Ok(icons::rounded(Tile { size, px }))
}

fn timeline(s: &Session, rate: f64) -> Result<Timeline> {
    let t = s.GetTimelineProperties()?;
    let start = t.StartTime()?.Duration;
    Ok(Timeline {
        position: t.Position()?.Duration - start,
        length: t.EndTime()?.Duration - start,
        updated: t.LastUpdatedTime()?.UniversalTime,
        rate,
    })
}

/// The current track, and its properties for fetching the art.
fn read(s: &Session) -> Result<(Track, GlobalSystemMediaTransportControlsSessionMediaProperties)> {
    let p = s.TryGetMediaPropertiesAsync()?.get()?;
    let info = s.GetPlaybackInfo()?;
    let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let rate = info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0);
    let track = Track {
        title: p.Title()?.to_string(),
        artist: p.Artist()?.to_string(),
        app: s.SourceAppUserModelId()?.to_string(),
        playing,
        time: timeline(s, rate).unwrap_or_default(),
        art: None,
    };
    Ok((track, p))
}

/// Keep `LATEST` up to date in the background. Art comes back `size` pixels square; `changed`
/// runs after every visible change.
pub fn start(size: usize, changed: impl Fn() + Send + 'static) -> Sender<Command> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut manager = None;
        let mut age = 0; // polls since the track changed
        loop {
            if manager.is_none() {
                manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|a| a.get()).ok();
            }
            let session = manager.as_ref().and_then(|m| m.GetCurrentSession().ok());
            let old = LATEST.lock().unwrap().clone();
            let new =
                session.as_ref().and_then(|s| read(s).ok()).filter(|(t, _)| !t.title.is_empty()).map(|(mut t, p)| {
                    let kept = old.as_ref().filter(|o| o.title == t.title && o.artist == t.artist && o.app == t.app);
                    age = if kept.is_some() { age + 1 } else { 0 };
                    t.art = kept.and_then(|o| o.art.clone());
                    // Players often publish the title first and the right picture a moment later.
                    if age < 3 || (t.art.is_none() && age < 10) {
                        if let Ok(a) = art(&p, size) {
                            if t.art.as_ref().is_none_or(|o| o.px != a.px) {
                                t.art = Some(Arc::new(a));
                            }
                        }
                    }
                    t
                });
            let same = match (&old, &new) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same(b),
                _ => false,
            };
            let active = new.is_some();
            if !same {
                *LATEST.lock().unwrap() = new;
                changed();
            }
            match rx.recv_timeout(Duration::from_millis(if active { 1000 } else { 2500 })) {
                Ok(c) => {
                    if let Some(s) = &session {
                        let _ = match c {
                            Command::Previous => s.TrySkipPreviousAsync(),
                            Command::Toggle => s.TryTogglePlayPauseAsync(),
                            Command::Next => s.TrySkipNextAsync(),
                        }
                        .and_then(|a| a.get());
                        std::thread::sleep(Duration::from_millis(120)); // let the player react
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    tx
}

/// Is `app` (an app id from the media controls) the program with this id or exe?
pub fn matches(app: &str, aumid: &str, exe: &str) -> bool {
    let file = |p: &str| p.rsplit('\\').next().unwrap_or("").to_lowercase();
    !app.is_empty()
        && (app.eq_ignore_ascii_case(aumid)
            || (!exe.is_empty() && (file(app) == file(exe) || file(app) + ".exe" == file(exe))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_moves_on_only_while_playing() {
        let t = Timeline { position: 30 * SECOND, length: 120 * SECOND, updated: 1000 * SECOND, rate: 1.0 };
        assert_eq!(t.progress(false, 1030 * SECOND), Some(0.25));
        assert_eq!(t.progress(true, 1030 * SECOND), Some(0.5));
        assert_eq!(Timeline { rate: 2.0, ..t.clone() }.progress(true, 1030 * SECOND), Some(0.75));
        assert_eq!(t.progress(true, 9000 * SECOND), Some(1.0), "stops at the end");
        assert_eq!(t.progress(true, 900 * SECOND), Some(0.25), "clock went backwards");
    }

    #[test]
    fn progress_copes_with_missing_times() {
        assert_eq!(Timeline::default().progress(true, 5), None);
        let t = Timeline { position: 60 * SECOND, length: 120 * SECOND, updated: 0, rate: 1.0 };
        assert_eq!(t.progress(true, i64::MAX / 2), Some(0.5));
    }

    #[test]
    fn players_match_their_app() {
        assert!(matches("Chrome", "Chrome", ""));
        assert!(matches("Spotify.exe", "", "c:\\x\\spotify.exe"));
        assert!(matches("Chrome", "", "c:\\google\\chrome.exe"));
        assert!(!matches("Chrome", "BrowserClaw.X", "c:\\x\\other.exe"));
        assert!(!matches("", "", ""));
    }
}
