// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! What a user can send when Aulos dies at launch. A release build on Windows is a GUI program
//! without a console, so a panic would otherwise vanish silently: [`install`] records it in
//! `crash.log` (and, on Windows, tells the user where) before the process ends, and [`log_file`]
//! keeps the log of a Windows release build in `aulos.log`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use aulos_core::paths::config_dir;

/// A report is a few KiB (backtrace included); past this size the log is moved to `crash.log.old`
/// (replacing the previous one) and a fresh one is started, so it cannot grow without bound over
/// years of use.
const MAX_LOG_BYTES: u64 = 256 * 1024;
/// Reports written per run. A worker that panics in a loop would otherwise capture a backtrace
/// (slow) and write it to disk on every iteration; the first few say everything.
const MAX_REPORTS_PER_RUN: u32 = 16;
static REPORTS: AtomicU32 = AtomicU32::new(0);

/// The panic report file, next to the settings.
fn crash_path() -> PathBuf {
    config_dir().join("crash.log")
}

/// Where a Windows release build writes its log: it has no console to print to.
#[cfg(all(windows, not(debug_assertions)))]
pub fn log_file() -> Option<std::fs::File> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::File::create(dir.join("aulos.log")).ok()
}

/// Appends every panic to `crash.log` (message, location, thread, backtrace), then runs the
/// hook that was installed before, so the usual stderr report is kept. On Windows a dialog names
/// the file, since there is no console to read the report from.
pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let path = crash_path();
        let thread = std::thread::current();
        if REPORTS.fetch_add(1, Ordering::Relaxed) >= MAX_REPORTS_PER_RUN {
            previous(info);
            return;
        }
        let report = format!(
            "Aulos {} panicked on thread '{}' ({}):\n{info}\n\n{}\n\n",
            env!("CARGO_PKG_VERSION"),
            thread.name().unwrap_or("<unnamed>"),
            std::env::consts::OS,
            std::backtrace::Backtrace::force_capture(),
        );
        rotate(&path);
        let written = path
            .parent()
            .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .and_then(|mut file| file.write_all(report.as_bytes()))
                .is_ok();
        // Only the UI thread's panic ends the process; a worker's is caught and must not stall
        // behind a modal dialog.
        #[cfg(windows)]
        if thread.name() == Some("main") {
            message_box(&info.to_string(), written.then_some(&path));
        }
        #[cfg(not(windows))]
        let _ = written;
        previous(info);
    }));
}

/// Starts a new log when the current one is past [`MAX_LOG_BYTES`], keeping it as `crash.log.old`.
/// A file that cannot be inspected or moved is no reason to lose the report: the append goes on.
fn rotate(path: &std::path::Path) {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES) {
        let _ = std::fs::rename(path, path.with_extension("log.old"));
    }
}

/// Shows the panic message and the report's location. Blocks until dismissed, which is what
/// keeps the process from ending before the user has seen it.
#[cfg(windows)]
fn message_box(message: &str, report: Option<&PathBuf>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let mut text = format!("{}\n\n{message}", aulos_core::fl!("crash-stopped"));
    if let Some(path) = report {
        text.push_str(&format!(
            "\n\n{}\n{}\n\n{}",
            aulos_core::fl!("crash-report-saved"),
            path.display(),
            aulos_core::fl!("crash-attach")
        ));
    }
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let (text, title) = (wide(&text), wide("Aulos"));
    // SAFETY: both buffers are NUL-terminated and outlive the call; a null owner is allowed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
