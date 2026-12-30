#![windows_subsystem = "windows"]

//! NearMount for Windows — Fluent 2 client.
//!
//! Win32 window + Direct2D/DirectWrite + Taffy layout, styled as a WinUI 3 app
//! (Segoe UI Variable, NavigationView rail, cards, system accent), with the
//! discovered-device worker and Dokan mount wired behind the UI.

mod paths;
mod platform;
mod ui;
mod updater;
mod worker;

fn main() -> windows::core::Result<()> {
    platform::window::run()
}
