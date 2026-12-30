//! Embeds the NearMount application icon into the Windows executable so
//! Explorer shortcuts and the taskbar show the product icon.
//!
//! Uses the Windows SDK resource compiler that ships with the MSVC build
//! tools. If it is not installed the build continues and the app still sets
//! the window and tray icon at runtime from the embedded .ico bytes.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("RC_EXE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    versions.sort();
    versions.reverse();
    for version in versions {
        let candidate = version.join("x64").join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/nearmount.ico");
    println!("cargo:rerun-if-changed=assets/nearmount-128.png");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico_path = manifest_dir.join("assets").join("nearmount.ico");
    if !ico_path.is_file() {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found; executable resource icon skipped");
        return;
    };

    let escaped = ico_path.display().to_string().replace('\\', "\\\\");
    let rc_file = out_dir.join("nearmount.rc");
    let res_file = out_dir.join("nearmount_icon.res");
    if fs::write(&rc_file, format!("1 ICON \"{escaped}\"\n")).is_err() {
        return;
    }
    let status = Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status();
    match status {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg={}", res_file.display());
        }
        Ok(status) => println!("cargo:warning=rc.exe exited with {status}; resource icon skipped"),
        Err(error) => println!("cargo:warning=rc.exe could not start: {error}"),
    }
}
