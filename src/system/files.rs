//! Win+E for a file manager other than Explorer. Such programs register themselves for it, but
//! Windows asks that registration only when the shortcut comes from elsewhere, not for the key.

use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

/// The program this user set for Win+E, if it is there. Read at each press, so that undoing the
/// setting gives the key back to Windows at once.
pub fn chosen() -> Option<String> {
    let mut b = [0u16; 1024];
    let mut size = size_of_val(&b) as u32;
    let key = w!("Software\\Classes\\CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\\shell\\opennewwindow\\command");
    // Expands %LOCALAPPDATA% as well.
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, None, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut size))
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let text = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0)?]);
    program(&text).filter(|p| std::path::Path::new(p).is_file())
}

fn program(command: &str) -> Option<String> {
    let c = command.trim();
    let p = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => c,
    };
    (!p.is_empty()).then(|| p.to_string())
}

pub fn open(program: &str) {
    // Its window should come to the front, not flash behind the others.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    crate::system::desktop::open(program);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_in_a_command() {
        assert_eq!(program(r#" "C:\A b\f.exe" "%1" "#).as_deref(), Some(r"C:\A b\f.exe"));
        assert_eq!(program(r"C:\Ab\f.exe").as_deref(), Some(r"C:\Ab\f.exe"));
        assert_eq!((program(""), program("\"\"")), (None, None));
    }

    /// What is set on this computer.
    #[test]
    #[ignore]
    fn show_chosen() {
        println!("{:?}", chosen());
    }
}
