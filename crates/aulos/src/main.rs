// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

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
