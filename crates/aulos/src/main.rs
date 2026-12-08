// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

// A release build on Windows is a GUI program: no console window behind it (a console would end
// the app when closed). Its log and panics go to files, see `crash_log`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(desktop)]
fn main() {
    aulos_app::run();
}

// The browser: trunk runs this when the page loads.
#[cfg(target_arch = "wasm32")]
fn main() {
    aulos_app::run_web();
}

// Android enters through the library (`android_main`).
#[cfg(target_os = "android")]
fn main() {}
