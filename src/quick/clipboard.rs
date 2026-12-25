//! Copying and pasting passwords.

use super::*;

/// Puts text on the clipboard but keeps it out of the clipboard history and off other devices.
pub(super) fn copy_secret(h: HWND, text: &str) -> Result<()> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        let put = |format: u32, bytes: &[u8]| -> Result<()> {
            let m = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(m) as *mut u8, bytes.len());
            let _ = GlobalUnlock(m);
            SetClipboardData(format, Some(HANDLE(m.0))).map(|_| ())
        };
        OpenClipboard(Some(h))?;
        let done = EmptyClipboard().and_then(|_| {
            for name in [
                w!("CanIncludeInClipboardHistory"),
                w!("CanUploadToCloudClipboard"),
                w!("ExcludeClipboardContentFromMonitorProcessing"),
            ] {
                put(RegisterClipboardFormatW(name), &0u32.to_le_bytes())?;
            }
            put(13, &text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
            // CF_UNICODETEXT
        });
        let _ = CloseClipboard();
        done
    }
}

pub(super) fn pasted(h: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(Some(h)).ok()?;
        let text = GetClipboardData(13).ok().and_then(|d| {
            let m = HGLOBAL(d.0);
            let p = GlobalLock(m) as *const u16;
            if p.is_null() {
                return None;
            }
            let t = std::slice::from_raw_parts(p, GlobalSize(m) / 2);
            let t = String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())]);
            let _ = GlobalUnlock(m);
            Some(t)
        });
        let _ = CloseClipboard();
        text
    }
}
