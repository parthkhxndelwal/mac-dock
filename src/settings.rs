//! %APPDATA%\mac-dock\settings.txt: `name = value` lines. Saving the file applies it at once.

use std::path::PathBuf;
use std::time::SystemTime;

const DEFAULT: &str = "\
# Dock settings. Save this file and the dock restarts with them.
# Delete it to go back to the defaults.

# Icon size, 24 to 96
icon-size = 44

# Hovered icon size in percent, 100 to 250 (100 is no zoom)
magnify = 101

# Slide away when a window covers the dock: 1 yes, 0 always on top
hide = 1

# Weather city, looked up at open-meteo.com. Empty means no weather, and nothing is sent.
city =

# Our own Quick Settings panel: 1 yes, 0 Windows' panel
quick = 1

# Our own Start menu, also on the Windows key: 1 yes, 0 Windows' Start
start = 1

# Windows' chip with the desktop's name after switching desktops: 1 shown, 0 hidden
desktop-name = 0

# Show notifications in the dock instead of Windows' pop-ups: 1 yes, 0 no
notifications = 1

# Unfold the desktop when the laptop's lid is lifted: how long in milliseconds, 0 for not at all
lid = 800

# Play the opening animation when the dock starts: 1 yes, 0 no
intro = 1
";

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("mac-dock")
}

pub fn file() -> PathBuf {
    folder().join("settings.txt")
}

/// Write the commented defaults if there is no file yet.
pub fn ensure() {
    if !file().exists() {
        let _ = std::fs::create_dir_all(folder());
        let _ = std::fs::write(file(), DEFAULT);
    }
}

pub fn changed() -> Option<SystemTime> {
    std::fs::metadata(file()).and_then(|m| m.modified()).ok()
}

fn find(text: &str, name: &str) -> Option<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .find(|(n, _)| n.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim().to_string())
}

/// `--name value` on the command line wins over the file, and the file over the defaults.
pub fn get(name: &str) -> String {
    let a: Vec<String> = std::env::args().collect();
    let flag = format!("--{name}");
    a.iter()
        .position(|x| *x == flag)
        .and_then(|i| a.get(i + 1).cloned())
        .or_else(|| find(&std::fs::read_to_string(file()).ok()?, name))
        .or_else(|| find(DEFAULT, name))
        .unwrap_or_default()
}

pub fn number(name: &str, lo: f32, hi: f32) -> f32 {
    let default = find(DEFAULT, name).and_then(|v| v.parse().ok()).unwrap_or(lo);
    get(name).parse().ok().filter(|v: &f32| v.is_finite()).unwrap_or(default).clamp(lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_and_ignores_comments() {
        let t = "\u{feff}# city = Nowhere\r\n  City = New Delhi \r\nmagnify=120\nbroken line\ncity = Second\n";
        assert_eq!(find(t, "city").as_deref(), Some("New Delhi"));
        assert_eq!(find(t, "magnify").as_deref(), Some("120"));
        assert_eq!(find(t, "hide"), None);
        assert_eq!(find("city =", "city").as_deref(), Some(""));
    }

    #[test]
    fn every_setting_has_a_default() {
        for n in ["icon-size", "magnify", "hide", "quick", "start", "notifications", "lid", "intro"] {
            assert!(find(DEFAULT, n).is_some_and(|v| !v.is_empty()), "{n}");
        }
    }
}
