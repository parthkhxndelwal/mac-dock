//! Weather from Open-Meteo.com. The only thing sent is the city's name, then its coordinates.

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

const REFRESH: Duration = Duration::from_secs(20 * 60);
const STALE: Duration = Duration::from_secs(3 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub name: &'static str,
    pub sky: Sky,
    pub high: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub city: String,
    pub now: i32,
    pub sky: Sky,
    pub days: Vec<Day>, // tomorrow onwards
}

pub static LATEST: Mutex<Option<Weather>> = Mutex::new(None);

impl Sky {
    /// From the WMO weather codes Open-Meteo uses.
    fn from_code(c: i64) -> Sky {
        match c {
            0 | 1 => Sky::Clear,
            2 => Sky::Partly,
            45 | 48 => Sky::Fog,
            51..=67 | 80..=82 => Sky::Rain,
            71..=77 | 85 | 86 => Sky::Snow,
            95..=99 => Sky::Storm,
            _ => Sky::Cloudy,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Sky::Clear => "Clear",
            Sky::Partly => "Partly cloudy",
            Sky::Cloudy => "Cloudy",
            Sky::Fog => "Fog",
            Sky::Rain => "Rain",
            Sky::Snow => "Snow",
            Sky::Storm => "Thunderstorm",
        }
    }
}

fn weekday(date: &str) -> Option<&'static str> {
    let mut p = date.split('-').map(|n| n.parse::<i32>().ok());
    let (mut y, m, d) = (p.next()??, p.next()??, p.next()??);
    const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let shift = *SHIFT.get((m as usize).wrapping_sub(1))?;
    if m < 3 {
        y -= 1;
    }
    Some(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][((y + y / 4 - y / 100 + y / 400 + shift + d) % 7) as usize])
}

pub fn parse_forecast(city: &str, json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let (now, daily) = (&v["current"], &v["daily"]);
    let days = daily["time"]
        .as_array()?
        .iter()
        .enumerate()
        .skip(1)
        .take(3)
        .map(|(n, t)| {
            Some(Day {
                name: weekday(t.as_str()?)?,
                sky: Sky::from_code(daily["weather_code"][n].as_i64()?),
                high: daily["temperature_2m_max"][n].as_f64()?.round() as i32,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Weather {
        city: city.into(),
        now: now["temperature_2m"].as_f64()?.round() as i32,
        sky: Sky::from_code(now["weather_code"].as_i64()?),
        days,
    })
}

fn parse_place(json: &str) -> Option<(f64, f64)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = &v["results"][0];
    Some((r["latitude"].as_f64()?, r["longitude"].as_f64()?))
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn get(host: &str, path: &str) -> Option<String> {
    unsafe {
        let ok = |h: *mut core::ffi::c_void| (!h.is_null()).then_some(Handle(h));
        let session =
            ok(WinHttpOpen(w!("mac-dock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000).ok()?;
        let link = ok(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let req = ok(WinHttpOpenRequest(
            link.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).ok()?;
        let mut body = vec![];
        let mut b = [0u8; 8192];
        loop {
            let mut n = 0;
            WinHttpReadData(req.0, b.as_mut_ptr() as *mut _, b.len() as u32, &mut n).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&b[..n as usize]);
            if body.len() > 1 << 20 {
                return None;
            }
        }
        String::from_utf8(body).ok()
    }
}

fn cache_file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("mac-dock").join("weather.json")
}

/// The last forecast, if recent, so the card is there from the first frame. The first line of
/// the file names its city.
fn cached(city: &str) -> Option<(SystemTime, Weather)> {
    let at = std::fs::metadata(cache_file()).ok()?.modified().ok()?;
    if at.elapsed().is_ok_and(|a| a > STALE) {
        return None;
    }
    let s = std::fs::read_to_string(cache_file()).ok()?;
    let (name, json) = s.split_once('\n')?;
    (name == city).then(|| parse_forecast(city, json).map(|w| (at, w)))?
}

/// Keep `LATEST` up to date in the background; `changed` runs after every change.
pub fn start(city: String, changed: impl Fn() + Send + 'static) {
    let mut last = SystemTime::UNIX_EPOCH;
    if let Some((at, w)) = cached(&city) {
        *LATEST.lock().unwrap() = Some(w);
        last = at;
    }
    std::thread::spawn(move || {
        let mut place = None;
        let mut wait = Duration::ZERO;
        let mut tried = last;
        if last != SystemTime::UNIX_EPOCH {
            wait = REFRESH;
        }
        loop {
            // Short naps against the wall clock, so waking from sleep refreshes promptly.
            if tried.elapsed().unwrap_or(REFRESH) < wait {
                std::thread::sleep(Duration::from_secs(20));
                continue;
            }
            tried = SystemTime::now();
            place = place.or_else(|| {
                get(
                    "geocoding-api.open-meteo.com",
                    &format!("/v1/search?name={}&count=1&language=en&format=json", encode(&city)),
                )
                .and_then(|j| parse_place(&j))
            });
            let json = place.and_then(|(lat, lon)| get("api.open-meteo.com", &format!(
                "/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code&daily=weather_code,temperature_2m_max&timezone=auto&forecast_days=4"
            )));
            let new = json.as_ref().and_then(|j| parse_forecast(&city, j));
            if let (Some(_), Some(j)) = (&new, &json) {
                last = tried;
                wait = REFRESH;
                let _ = std::fs::create_dir_all(cache_file().parent().unwrap());
                let _ = std::fs::write(cache_file(), format!("{city}\n{j}"));
            } else {
                wait = (wait * 2).clamp(Duration::from_secs(60), REFRESH);
            }
            let expired = last.elapsed().is_ok_and(|a| a > STALE);
            if new.is_some() || expired {
                let mut l = LATEST.lock().unwrap();
                if *l != new {
                    *l = new;
                    drop(l);
                    changed();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const JSON: &str = r#"{"current":{"time":"2026-12-24T18:45","temperature_2m":19.5,"weather_code":0},
        "daily":{"time":["2026-12-24","2026-12-25","2026-12-26","2026-12-27"],"weather_code":[1,2,3,95],"temperature_2m_max":[23.1,24.3,24.5,-0.4]}}"#;

    #[test]
    fn reads_a_forecast() {
        let w = parse_forecast("London", JSON).unwrap();
        assert_eq!((w.now, w.sky), (20, Sky::Clear));
        let d: Vec<_> = w.days.iter().map(|d| (d.name, d.sky, d.high)).collect();
        assert_eq!(d, [("Fri", Sky::Partly, 24), ("Sat", Sky::Cloudy, 25), ("Sun", Sky::Storm, 0)]);
    }

    #[test]
    fn bad_answers_give_nothing() {
        for j in [
            "",
            "{}",
            "<html>",
            r#"{"error":true,"reason":"x"}"#,
            r#"{"current":{"temperature_2m":1,"weather_code":1},"daily":{"time":["2026-12-24","soon"]}}"#,
        ] {
            assert_eq!(parse_forecast("x", j), None, "{j}");
        }
        assert_eq!(parse_place(r#"{"generationtime_ms":0.1}"#), None);
    }

    #[test]
    fn finds_places_and_weekdays() {
        assert_eq!(parse_place(r#"{"results":[{"latitude":28.65,"longitude":77.23}]}"#), Some((28.65, 77.23)));
        assert_eq!(weekday("2024-02-29"), Some("Thu"));
        assert_eq!(weekday("2027-01-01"), Some("Fri"));
        assert_eq!(weekday("2027-13-01"), None);
        assert_eq!(weekday("2027-00-01"), None);
        assert_eq!(encode("New Delhi&x=é"), "New%20Delhi%26x%3D%C3%A9");
    }
}
