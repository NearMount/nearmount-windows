//! HKCU Run autostart entry for NearMount.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::{PCWSTR, w};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn startup_command() -> String {
    match std::env::current_exe() {
        Ok(path) => format!("\"{}\" --background", path.display()),
        Err(_) => String::new(),
    }
}

/// Returns whether the current user's Run entry exists.
pub fn is_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            Some(0),
            KEY_QUERY_VALUE,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let name = wide("NearMount");
        let status = RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, None);
        let _ = RegCloseKey(key);
        status == ERROR_SUCCESS
    }
}

/// Creates or removes the Run entry that starts the app in the tray.
pub fn set_enabled(enabled: bool) -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), KEY_SET_VALUE, &mut key).is_err() {
            return false;
        }
        let name = wide("NearMount");
        let result = if enabled {
            let command = startup_command();
            if command.is_empty() {
                false
            } else {
                let data = wide(&command);
                let bytes = std::slice::from_raw_parts(
                    data.as_ptr() as *const u8,
                    data.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes))
                    == ERROR_SUCCESS
            }
        } else {
            let status = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
        };
        let _ = RegCloseKey(key);
        result
    }
}
