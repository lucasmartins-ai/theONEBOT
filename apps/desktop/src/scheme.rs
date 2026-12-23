//! Windows: registers `theonebot://` for the current user (HKCU, no admin), so
//! a link launches this executable. Rewritten on every start, so moving the
//! app folder fixes itself on the next launch.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set(path: &str, name: Option<&str>, value: &str) -> bool {
    let path = wide(path);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: documented registry calls with valid, NUL-terminated buffers.
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let name_w = name.map(wide);
        let data = wide(value);
        let ok = RegSetValueExW(
            key,
            name_w.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            0,
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        ) == ERROR_SUCCESS;
        RegCloseKey(key);
        ok
    }
}

pub fn register_theonebot_scheme() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.display().to_string();
    let base = r"Software\Classes\theonebot";
    let ok = set(base, None, "URL:theONEBOT")
        && set(base, Some("URL Protocol"), "")
        && set(&format!(r"{base}\DefaultIcon"), None, &format!("\"{exe}\",0"))
        && set(
            &format!(r"{base}\shell\open\command"),
            None,
            &format!("\"{exe}\" \"%1\""),
        );
    if !ok {
        eprintln!("theonebot: could not register theonebot:// for this user");
    }
}
