//! Windows DPAPI-protected local storage helpers.
//!
//! Sensitive NearMount files (saved devices, certificate pins and the client
//! identifier) are encrypted for the current Windows user with
//! `CryptProtectData`. Existing plaintext files from older versions are still
//! readable and are migrated to the encrypted format on first read.

use std::ffi::c_void;
use std::fs;
use std::io;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &[u8; 4] = b"NMP1";
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        data_in: *const DataBlob,
        data_descr: *const u16,
        optional_entropy: *const DataBlob,
        reserved: *const c_void,
        prompt: *const c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
    fn CryptUnprotectData(
        data_in: *const DataBlob,
        data_descr: *mut *mut u16,
        optional_entropy: *const DataBlob,
        reserved: *const c_void,
        prompt: *const c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(mem: *mut c_void) -> *mut c_void;
}

pub fn is_protected(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

/// Encrypt bytes for the current Windows user with DPAPI.
pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    let len = u32::try_from(plain.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "data too large"))?;
    let input = DataBlob {
        cb_data: len,
        pb_data: if plain.is_empty() {
            ptr::null_mut()
        } else {
            plain.as_ptr() as *mut u8
        },
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let encrypted = if output.cb_data == 0 || output.pb_data.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() }
    };
    unsafe {
        LocalFree(output.pb_data as *mut c_void);
    }
    Ok(encrypted)
}

/// Decrypt bytes protected by [`protect`].
pub fn unprotect(encrypted: &[u8]) -> io::Result<Vec<u8>> {
    let len = u32::try_from(encrypted.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "data too large"))?;
    let input = DataBlob {
        cb_data: len,
        pb_data: if encrypted.is_empty() {
            ptr::null_mut()
        } else {
            encrypted.as_ptr() as *mut u8
        },
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let plain = if output.cb_data == 0 || output.pb_data.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() }
    };
    unsafe {
        LocalFree(output.pb_data as *mut c_void);
    }
    Ok(plain)
}

fn encode(text: &str) -> io::Result<Vec<u8>> {
    let encrypted = protect(text.as_bytes())?;
    let mut out = Vec::with_capacity(MAGIC.len() + encrypted.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&encrypted);
    Ok(out)
}

fn decode(data: &[u8]) -> io::Result<String> {
    let plain = if is_protected(data) {
        unprotect(&data[MAGIC.len()..])?
    } else {
        // Backward compatibility: files written by older versions were plain UTF-8.
        data.to_vec()
    };
    String::from_utf8(plain)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "secure file is not UTF-8"))
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write text encrypted with DPAPI, replacing the target atomically.
pub fn write_text(path: &Path, text: &str) -> io::Result<()> {
    let data = encode(text)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("nearmount-secure");
    let temp = path.with_file_name(format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temp, data)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// Read encrypted or legacy plaintext text; legacy files are migrated to the
/// encrypted format immediately. Missing files return `NotFound`.
pub fn read_text_migrating(path: &Path) -> io::Result<String> {
    let data = fs::read(path)?;
    let was_plaintext = !is_protected(&data);
    let text = decode(&data)?;
    if was_plaintext {
        let _ = write_text(path, &text);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_path(name: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "nearmount-secure-{}-{}-{}.txt",
            std::process::id(),
            name,
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn dpapi_round_trip() {
        let plain = b"device-id\tname\t1\t1\t1\n";
        let encrypted = protect(plain).unwrap();
        assert_ne!(encrypted, plain);
        assert_eq!(unprotect(&encrypted).unwrap(), plain);
    }

    #[test]
    fn write_and_read_encrypted_text() {
        let path = temp_path("roundtrip");
        let text = "abc123\tPhone\t1\t0\t1\n";
        write_text(&path, text).unwrap();
        let raw = fs::read(&path).unwrap();
        assert!(is_protected(&raw));
        assert!(!raw.windows(text.len()).any(|window| window == text.as_bytes()));
        assert_eq!(read_text_migrating(&path).unwrap(), text);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn legacy_plaintext_is_read_and_migrated() {
        let path = temp_path("legacy");
        fs::write(&path, "legacy-id\tName\t0\t0\t1\n").unwrap();
        assert!(!is_protected(&fs::read(&path).unwrap()));
        let text = read_text_migrating(&path).unwrap();
        assert_eq!(text, "legacy-id\tName\t0\t0\t1\n");
        let raw = fs::read(&path).unwrap();
        assert!(is_protected(&raw));
        assert_eq!(read_text_migrating(&path).unwrap(), text);
        let _ = fs::remove_file(&path);
    }
}
