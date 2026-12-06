// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

#[cfg(desktop)]
fn main() {
    aulos_app::run();
}

// Android and the browser enter through the library.
#[cfg(not(desktop))]
fn main() {}
