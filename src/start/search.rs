//! What the Start menu finds for some typed text, and in which order. Pure functions.

/// Name, other words people use for it, and the page.
pub const SETTINGS: &[(&str, &str, &str)] = &[
    ("Settings", "preferences options", "ms-settings:"),
    ("Display settings", "screen resolution brightness scale monitor hdr refresh rate", "ms-settings:display"),
    ("Night light", "blue light warm", "ms-settings:nightlight"),
    ("Graphics settings", "gpu video card", "ms-settings:display-advancedgraphics"),
    ("Sound settings", "audio volume speaker microphone output input", "ms-settings:sound"),
    ("Volume mixer", "app volume audio", "ms-settings:apps-volume"),
    ("Notifications", "alerts banners", "ms-settings:notifications"),
    ("Do not disturb", "focus assist quiet", "ms-settings:quiethours"),
    ("Focus", "timer pomodoro", "ms-settings:focus"),
    ("Power and battery", "sleep energy saver charge", "ms-settings:powersleep"),
    ("Storage", "disk space cleanup", "ms-settings:storagesense"),
    ("Nearby sharing", "share send", "ms-settings:crossdevice"),
    ("Multitasking", "snap windows virtual desktops alt tab", "ms-settings:multitasking"),
    ("Activation", "licence product key", "ms-settings:activation"),
    ("Troubleshoot", "fix problems", "ms-settings:troubleshoot"),
    ("Recovery", "reset this pc", "ms-settings:recovery"),
    ("Projecting to this PC", "cast wireless display", "ms-settings:project"),
    ("Remote Desktop settings", "rdp", "ms-settings:remotedesktop"),
    ("Clipboard settings", "history copy paste", "ms-settings:clipboard"),
    ("About this PC", "system info specs name rename version", "ms-settings:about"),
    ("Bluetooth and devices", "pair headphones earbuds", "ms-settings:bluetooth"),
    ("Printers and scanners", "print", "ms-settings:printers"),
    ("Mouse settings", "pointer speed scroll", "ms-settings:mousetouchpad"),
    ("Touchpad settings", "gestures trackpad", "ms-settings:devices-touchpad"),
    ("Camera settings", "webcam", "ms-settings:camera"),
    ("USB settings", "", "ms-settings:usb"),
    ("AutoPlay", "removable drive", "ms-settings:autoplay"),
    ("Network and internet", "connection status ethernet", "ms-settings:network-status"),
    ("Wi-Fi settings", "wifi wireless internet", "ms-settings:network-wifi"),
    ("VPN settings", "private network", "ms-settings:network-vpn"),
    ("Mobile hotspot", "tethering share internet", "ms-settings:network-mobilehotspot"),
    ("Airplane mode", "flight aeroplane", "ms-settings:network-airplanemode"),
    ("Proxy settings", "", "ms-settings:network-proxy"),
    ("Data usage", "metered", "ms-settings:datausage"),
    ("Personalisation", "personalization theme", "ms-settings:personalization"),
    ("Background", "wallpaper desktop picture", "ms-settings:personalization-background"),
    ("Colours", "colors dark mode light accent", "ms-settings:colors"),
    ("Themes", "", "ms-settings:themes"),
    ("Lock screen", "", "ms-settings:lockscreen"),
    ("Taskbar settings", "", "ms-settings:taskbar"),
    ("Fonts", "typeface", "ms-settings:fonts"),
    ("Installed apps", "uninstall remove programs add", "ms-settings:appsfeatures"),
    ("Default apps", "browser open with file type", "ms-settings:defaultapps"),
    ("Optional features", "", "ms-settings:optionalfeatures"),
    ("Startup apps", "autostart boot", "ms-settings:startupapps"),
    ("Your account", "profile picture user", "ms-settings:yourinfo"),
    ("Sign-in options", "password pin fingerprint face hello", "ms-settings:signinoptions"),
    ("Email and accounts", "", "ms-settings:emailandaccounts"),
    ("Other users", "family add user", "ms-settings:otherusers"),
    ("Date and time", "clock timezone", "ms-settings:dateandtime"),
    ("Language and region", "country format keyboard layout", "ms-settings:regionlanguage"),
    ("Typing settings", "keyboard autocorrect", "ms-settings:typing"),
    ("Speech settings", "voice", "ms-settings:speech"),
    ("Game Mode", "", "ms-settings:gaming-gamemode"),
    ("Game Bar", "xbox controller", "ms-settings:gaming-gamebar"),
    ("Captures", "screen recording", "ms-settings:gaming-gamedvr"),
    ("Accessibility", "ease of access", "ms-settings:easeofaccess"),
    ("Text size", "bigger font", "ms-settings:easeofaccess-display"),
    ("Mouse pointer and touch", "cursor size", "ms-settings:easeofaccess-mousepointer"),
    ("Magnifier settings", "zoom", "ms-settings:easeofaccess-magnifier"),
    ("Live captions settings", "subtitles", "ms-settings:easeofaccess-closedcaptioning"),
    ("Accessibility keyboard", "sticky keys on-screen", "ms-settings:easeofaccess-keyboard"),
    ("Windows Security", "virus antivirus defender firewall", "windowsdefender:"),
    ("Location settings", "gps privacy", "ms-settings:privacy-location"),
    ("Camera privacy", "webcam permission", "ms-settings:privacy-webcam"),
    ("Microphone privacy", "mic permission", "ms-settings:privacy-microphone"),
    ("Search permissions", "indexing history", "ms-settings:search-permissions"),
    ("Windows Update", "updates upgrade", "ms-settings:windowsupdate"),
    ("Windows Update history", "", "ms-settings:windowsupdate-history"),
    ("For developers", "developer mode", "ms-settings:developers"),
];

/// Lower case, split at anything that is not a letter or digit, and inside names like "OneNote".
fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut fresh = true;
    let mut lower = false;
    for c in s.chars() {
        if !c.is_alphanumeric() {
            // "What's" is one word.
            fresh |= c != '\'' && c != '’';
            continue;
        }
        if fresh || (c.is_uppercase() && lower) {
            out.push(String::new());
        }
        out.last_mut().unwrap().extend(c.to_lowercase());
        (fresh, lower) = (false, c.is_lowercase());
    }
    out
}

/// Edits between two words, a swapped pair counting as one; anything above `most` is None.
fn typos(a: &[char], b: &[char], most: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let (mut before, mut last) = (vec![0; b.len() + 1], (0..=b.len()).collect::<Vec<_>>());
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            row[j] = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + (a[i - 1] != b[j - 1]) as usize);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        (before, last) = (last, row);
    }
    Some(last[b.len()]).filter(|n| *n <= most)
}

/// How well `query` matches a name, 0..=1000. None if it does not.
pub fn score(query: &str, name: &str) -> Option<u32> {
    let parts: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
    if parts.is_empty() {
        return None;
    }
    let (q, n) = (parts.join(" "), name.to_lowercase());
    if n == q {
        return Some(1000);
    }
    // Among equals the name with less left over is the better guess.
    let spare = (n.chars().count().saturating_sub(q.chars().count()) as u32).min(40);
    if n.starts_with(&q) {
        return Some(900 - spare);
    }
    let w = words(name);
    let joined = w.concat();
    let solid: String = words(query).concat();
    if solid.is_empty() {
        return n.contains(&q).then_some(500);
    }
    if joined.starts_with(&solid) {
        return Some(850 - spare); // "whatsapp", "wifi", "power point"
    }
    let q_words = words(query);
    if q_words.iter().all(|p| w.iter().any(|x| x.starts_with(p.as_str()))) {
        let first = w.iter().position(|x| x.starts_with(q_words[0].as_str())).unwrap_or(0) as u32;
        return Some(800 - spare - first.min(5) * 5);
    }
    let initials: String = w.iter().filter_map(|x| x.chars().next()).collect();
    if solid.chars().count() >= 2 && initials.contains(&solid) {
        return Some(if initials.starts_with(&solid) { 740 } else { 680 } - spare);
    }
    // "vs code": part initials, part words.
    if q_words.len() > 1
        && q_words
            .iter()
            .all(|p| (p.len() > 1 && initials.contains(p.as_str())) || w.iter().any(|x| x.starts_with(p.as_str())))
    {
        return Some(700 - spare);
    }
    if solid.chars().count() >= 2 && joined.contains(&solid) {
        return Some(600 - spare);
    }
    // A few slips, but never in the first letter of something short.
    let p: Vec<char> = solid.chars().collect();
    let most = match p.len() {
        0..=3 => return None,
        4..=6 => 1,
        _ => 2,
    };
    let near = |target: &str| {
        let t: Vec<char> = target.chars().collect();
        // The word may be only half typed.
        (p.len().saturating_sub(most)..=(p.len() + most).min(t.len()))
            .filter_map(|n| typos(&p, &t[..n], most))
            .min()
            .filter(|_| p.len() > 6 || t.first() == p.first())
    };
    w.iter().map(String::as_str).chain([joined.as_str()]).filter_map(near).min().map(|e| 420 - 80 * e as u32 - spare)
}

/// `score` with the words people use for a settings page as a weaker match.
pub fn score_setting(query: &str, name: &str, also: &str) -> Option<u32> {
    let by_name = score(query, name).map(|s| s.saturating_sub(60));
    let typed = query.trim().to_lowercase();
    let by_word = (typed.chars().count() >= 3 && !also.is_empty())
        .then(|| {
            typed
                .split_whitespace()
                .all(|p| also.split(' ').chain(name.to_lowercase().split(' ')).any(|w| w.starts_with(p)))
                .then_some(560)
        })
        .flatten();
    by_name.max(by_word)
}

/// Extra points for something opened often or lately. Enough to win within a kind of match, and
/// to lift a favourite just over the next kind.
pub fn habit(count: u32, days_ago: Option<f32>) -> u32 {
    let often = ((count as f32 + 1.0).ln() * 22.0).min(90.0);
    let lately = days_ago.map_or(0.0, |d| 40.0 * (-d.max(0.0) / 7.0).exp());
    (often + lately) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(q: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut v: Vec<_> = names.iter().filter_map(|n| score(q, n).map(|s| (s, *n))).collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.0));
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn kinds_of_match_come_in_order() {
        let s = |q, n| score(q, n).unwrap();
        assert!(s("code", "Code") > s("code", "Code Runner"));
        assert!(s("code", "Code Runner") > s("code", "Visual Studio Code"));
        assert!(s("code", "Visual Studio Code") > s("vsc", "Visual Studio Code"));
        assert!(s("vsc", "Visual Studio Code") > s("ode", "Visual Studio Code"));
        assert!(s("ode", "Visual Studio Code") > s("viusal", "Visual Studio Code"));
    }

    #[test]
    fn finds_things_the_way_people_type() {
        assert_eq!(best("note", &["OneNote", "Sticky Notes", "Notepad"])[0], "Notepad");
        assert_eq!(best("vs code", &["Visual Studio Code", "Vault"]), ["Visual Studio Code"]);
        assert_eq!(best("studio code", &["Visual Studio 2022", "Visual Studio Code"]), ["Visual Studio Code"]);
        assert_eq!(best("whatsap", &["WhatsApp"]), ["WhatsApp"]);
        assert_eq!(best("whats app", &["WhatsApp"]), ["WhatsApp"]);
        assert_eq!(best("one note", &["OneNote"]), ["OneNote"]);
        assert_eq!(best("vlc", &["VLC media player"]), ["VLC media player"]);
        assert_eq!(best("  ", &["Anything"]), Vec::<&str>::new());
        assert_eq!(best("c++", &["Dev-C++"]), ["Dev-C++"]);
        assert_eq!(best("7", &["7-Zip File Manager"]), ["7-Zip File Manager"]);
    }

    #[test]
    fn small_slips_are_forgiven_and_large_ones_are_not() {
        for q in ["chorme", "chrme", "chrone", "chromee"] {
            assert_eq!(best(q, &["Google Chrome"]), ["Google Chrome"], "{q}");
        }
        assert_eq!(best("caluclator", &["Calculator"]), ["Calculator"]);
        assert_eq!(best("exce", &["Excel", "Teams"]), ["Excel"]);
        assert!(best("abc", &["Abd"]).is_empty());
        assert!(best("spotify", &["Snipping Tool"]).is_empty());
        assert!(best("zoom", &["Room Planner"]).is_empty());
    }

    #[test]
    fn habits_break_ties_but_do_not_beat_a_clearly_better_match() {
        assert!(habit(0, None) == 0 && habit(5, Some(1.0)) > habit(5, Some(30.0)) && habit(9, None) > habit(2, None));
        let most = habit(100_000, Some(0.0));
        assert!(score("pho", "Photos").unwrap() > score("hot", "Photos").unwrap() + most);
        assert!(score("code", "Visual Studio Code").unwrap() + most > score("code", "Code Runner").unwrap());
    }

    #[test]
    fn settings_are_found_by_other_words() {
        let find = |q: &str| {
            let mut v: Vec<_> =
                SETTINGS.iter().filter_map(|(n, a, _)| score_setting(q, n, a).map(|s| (s, *n))).collect();
            v.sort_by_key(|a| std::cmp::Reverse(a.0));
            v.first().map(|x| x.1)
        };
        assert_eq!(find("wallpaper"), Some("Background"));
        assert_eq!(find("wifi"), Some("Wi-Fi settings"));
        assert_eq!(find("dark mode"), Some("Colours"));
        assert_eq!(find("bluetooth"), Some("Bluetooth and devices"));
        assert_eq!(find("uninstall"), Some("Installed apps"));
        assert_eq!(find("update"), Some("Windows Update"));
        assert_eq!(find("qqqq"), None);
        assert!(SETTINGS.iter().all(|s| s.2.contains(':')));
    }

    #[test]
    fn words_split_inside_names() {
        assert_eq!(words("OneNote for Windows"), ["one", "note", "for", "windows"]);
        assert_eq!(words("What's new"), ["whats", "new"]);
        assert_eq!(words("7-Zip"), ["7", "zip"]);
        assert_eq!(words("VLC"), ["vlc"]);
    }
}
