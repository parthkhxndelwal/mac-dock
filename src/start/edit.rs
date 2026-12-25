//! The text in the search field.

use super::*;

#[derive(Default, Debug)]
pub(super) struct Edit {
    pub(super) text: Vec<char>,
    pub(super) caret: usize,
    /// All of it is selected.
    pub(super) all: bool,
}

impl Edit {
    pub(super) fn string(&self) -> String {
        self.text.iter().collect()
    }
    pub(super) fn insert(&mut self, s: &str) {
        if self.all {
            *self = Edit::default();
        }
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.text.len() < 200 && !(self.text.is_empty() && c == ' ') {
                self.text.insert(self.caret, c);
                self.caret += 1;
            }
        }
    }
    pub(super) fn word_left(&self) -> usize {
        let mut n = self.caret;
        while n > 0 && self.text[n - 1] == ' ' {
            n -= 1;
        }
        while n > 0 && self.text[n - 1] != ' ' {
            n -= 1;
        }
        n
    }
    pub(super) fn delete(&mut self, back: bool, word: bool) {
        if self.all {
            *self = Edit::default();
        } else if back {
            let from = if word { self.word_left() } else { self.caret.saturating_sub(1) };
            self.text.drain(from..self.caret);
            self.caret = from;
        } else if self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }
    pub(super) fn go(&mut self, to: usize) {
        self.caret = to.min(self.text.len());
        self.all = false;
    }
}

pub(super) fn clipboard() -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    const TEXT: u32 = 13; // CF_UNICODETEXT
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(TEXT).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let most = (GlobalSize(g) / 2).min(400);
            let all = std::slice::from_raw_parts(p, most);
            let s = String::from_utf16_lossy(&all[..all.iter().position(|c| *c == 0).unwrap_or(most)]);
            let _ = GlobalUnlock(g);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}
