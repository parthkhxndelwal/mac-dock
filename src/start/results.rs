//! What a search finds.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Hit {
    App(usize),
    Setting(usize),
    /// Hand the text to Windows' own search.
    Windows,
}

/// Results in order, with the title of the section each one starts.
pub(super) fn find(query: &str, apps: &[Entry], now: i64) -> Vec<(Hit, Option<&'static str>)> {
    let mut all: Vec<(u32, Hit)> = apps
        .iter()
        .enumerate()
        .filter_map(|(n, a)| {
            let s = search::score(query, &a.name)?;
            let days = (a.last > 0).then(|| (now - a.last) as f32 / 86400.0);
            let s = s + search::habit(a.count, days);
            Some((if a.is_extra() { s.saturating_sub(300) } else { s }, Hit::App(n)))
        })
        .collect();
    all.extend(
        search::SETTINGS
            .iter()
            .enumerate()
            .filter_map(|(n, (name, also, _))| Some((search::score_setting(query, name, also)?, Hit::Setting(n)))),
    );
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut out = vec![];
    let is_app = |h: &Hit| matches!(h, Hit::App(_));
    if !all.is_empty() {
        out.push((all.remove(0).1, Some("Best match")));
    }
    // Loose matches are noise next to good ones.
    let good = all.first().map_or(0, |a| a.0);
    // One or two letters in the middle of a word say little.
    let floor = if good >= 740 && query.trim().chars().count() <= 2 {
        600
    } else if good >= 600 {
        440
    } else {
        0
    };
    all.retain(|a| a.0 >= floor);
    // Windows' Settings is an app as well as a page.
    all.retain(|(_, h)| *h != Hit::Setting(0) || !apps.iter().any(|a| a.name == search::SETTINGS[0].0));
    // Few enough that the last row, which searches on, stays in sight.
    let pages = all.iter().filter(|a| !is_app(&a.1)).count().min(2);
    for (apps, title, most) in
        [(true, "Apps", 6 - pages), (false, "Settings", 6 - all.iter().filter(|a| is_app(&a.1)).count().min(6 - pages))]
    {
        let found = all.iter().filter(|(_, h)| is_app(h) == apps).take(most).enumerate();
        out.extend(found.map(|(n, (_, h))| (h.clone(), (n == 0).then_some(title))));
    }
    let title = if out.is_empty() { "No apps or settings found" } else { "Files and the web" };
    out.push((Hit::Windows, Some(title)));
    out
}

pub(super) fn windows_search(text: &str) -> String {
    let mut s = String::from("ms-search://query=");
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() {
            s.push(b as char)
        } else {
            s += &format!("%{b:02X}")
        }
    }
    s
}
