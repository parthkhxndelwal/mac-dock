//! What a notification carries beyond its words: the sender's photo, and the icon of its app.
//!
//! Windows' listener only hands out the text, so the picture is looked up in the app's own
//! notification history. Only files on this computer are opened: a web address or a network share
//! would tell its owner that the notification was seen.

use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use windows::core::{w, Interface, Result, HSTRING};
use windows::ApplicationModel::Package;
use windows::Data::Xml::Dom::{XmlDocument, XmlElement};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows::UI::Notifications::ToastNotificationManager;

/// Windows itself allows notifications pictures of up to 3 MB.
const MOST: u64 = 3 << 20;

/// The picture in the place of the app's logo, still encoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Photo {
    pub file: Arc<Vec<u8>>,
    pub round: bool,
}

/// The sender's photo on the notification from `aumid` with these lines, if it has one.
pub fn photo(aumid: &str, lines: &[String], package: Option<&Package>) -> Option<Photo> {
    let id = HSTRING::from(aumid);
    let all = ToastNotificationManager::History().ok()?.GetHistoryWithId(&id).ok()?;
    let (src, round) =
        all.into_iter().filter_map(|t| t.Content().ok()).find(|d| says(d, lines)).and_then(|d| logo(&d).ok()?)?;
    let path = local(&src, package)?;
    // Apps without a photo at hand may send their own icon in its place.
    if registered_icon(aumid).is_some_and(|i| i == path) {
        return None;
    }
    Some(Photo { file: Arc::new(read(&path)?), round })
}

/// The icon an app without a package registered for its notifications.
pub fn app_icon(aumid: &str) -> Option<Vec<u8>> {
    read(&registered_icon(aumid)?)
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let m = std::fs::metadata(path).ok()?;
    (m.is_file() && (1..=MOST).contains(&m.len())).then(|| std::fs::read(path).ok())?
}

fn registered_icon(aumid: &str) -> Option<PathBuf> {
    if aumid.is_empty() {
        return None;
    }
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{aumid}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut b = [0u16; 520];
        let mut n = size_of_val(&b) as u32;
        let kinds = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let r =
            unsafe { RegGetValueW(root, &key, w!("IconUri"), kinds, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
        r.ok().ok()?;
        let text = String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]);
        local(&text, None)
    })
}

/// Does the notification have all of these lines?
fn says(d: &XmlDocument, lines: &[String]) -> bool {
    let texts = || -> Result<Vec<String>> {
        let l = d.GetElementsByTagName(&HSTRING::from("text"))?;
        (0..l.Length()?).map(|n| Ok(l.Item(n)?.InnerText()?.to_string())).collect()
    };
    let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let Ok(have) = texts().map(|t| t.iter().map(|t| flat(t)).collect::<Vec<_>>()) else { return false };
    !lines.is_empty() && lines.iter().all(|l| have.contains(&flat(l)))
}

/// Address of the picture that stands in for the app's logo, and whether it is to be a circle.
fn logo(d: &XmlDocument) -> Result<Option<(String, bool)>> {
    let l = d.GetElementsByTagName(&HSTRING::from("image"))?;
    for n in 0..l.Length()? {
        let i: XmlElement = l.Item(n)?.cast()?;
        let get = |name: &str| i.GetAttribute(&HSTRING::from(name)).map(|v| v.to_string()).unwrap_or_default();
        if get("placement").eq_ignore_ascii_case("appLogoOverride") {
            return Ok(Some((get("src"), get("hint-crop").eq_ignore_ascii_case("circle"))));
        }
    }
    Ok(None)
}

/// The file on this computer that an address stands for.
fn local(src: &str, package: Option<&Package>) -> Option<PathBuf> {
    let lower = src.to_ascii_lowercase();
    let after = |start: &str| lower.starts_with(start).then(|| src[start.len()..].to_string());
    let path = if let Some(rest) = after("file:///") {
        PathBuf::from(unescape(&rest))
    } else if let Some(rest) = after("ms-appx:///") {
        PathBuf::from(package?.InstalledPath().ok()?.to_string()).join(inner(&rest)?)
    } else if let Some(rest) = after("ms-appdata:///") {
        let (which, rest) = rest.split_once('/')?;
        let folder = match which.to_ascii_lowercase().as_str() {
            "local" => "LocalState",
            "roaming" => "RoamingState",
            "temp" => "TempState",
            _ => return None,
        };
        let family = package?.Id().ok()?.FamilyName().ok()?.to_string();
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Packages").join(family).join(folder).join(inner(rest)?)
    } else {
        PathBuf::from(src)
    };
    let on_a_drive =
        matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)));
    (on_a_drive && path.is_absolute()).then(|| path.components().collect())
}

/// A path that stays within the folder it is joined to.
fn inner(rest: &str) -> Option<PathBuf> {
    let p = PathBuf::from(unescape(rest));
    p.components().all(|c| matches!(c, Component::Normal(_))).then_some(p)
}

/// `%20` and the like back to what they stand for.
fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = |n: usize| b.get(n).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(xml: &str) -> XmlDocument {
        let d = XmlDocument::new().unwrap();
        d.LoadXml(&HSTRING::from(xml)).unwrap();
        d
    }

    #[test]
    fn the_senders_photo_is_found() {
        let d = doc(concat!(
            "<toast scenario='incomingCall'><visual><binding template='ToastGeneric'>",
            "<image placement='hero' src='C:\\x\\big.jpg'/><text>Maya &amp; Co</text><text>Incoming  voice call</text>",
            "<image placement='appLogoOverride' hint-crop='circle' src='file:///C:/Me/My%20Photos/a.jpg'/>",
            "</binding></visual></toast>"
        ));
        let lines = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(says(&d, &lines(&["Maya & Co", "Incoming voice call"])));
        assert!(!says(&d, &lines(&["Maya & Co", "Missed call"])) && !says(&d, &[]));
        let (src, round) = logo(&d).unwrap().unwrap();
        assert!(round);
        assert_eq!(local(&src, None), Some(PathBuf::from("C:\\Me\\My Photos\\a.jpg")));
        assert_eq!(logo(&doc("<toast><image src='C:\\a.png'/></toast>")).unwrap(), None);
    }

    #[test]
    fn only_files_on_this_computer_are_opened() {
        assert!(local("C:\\Me\\a.png", None).is_some());
        for far in [
            "https://example.com/a.png",
            "\\\\server\\share\\a.png",
            "file://server/share/a.png",
            "file:///\\\\server/share/a.png",
            "//server/share/a.png",
            "a.png",
            "",
            "ms-appx:///a.png",
        ] {
            assert_eq!(local(far, None), None, "{far}");
        }
        assert!(inner("Assets/a%20b.png").is_some() && inner("../a.png").is_none() && inner("C:/a.png").is_none());
        assert_eq!(unescape("100%25 %C3%A9 %zz"), "100% é %zz");
    }
}
