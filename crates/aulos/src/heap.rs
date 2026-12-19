//! glibc heap trimming. Every thread that allocates gets its own malloc arena, and an arena keeps
//! what the thread freed (decode buffers, scan results) instead of returning it, so the resident
//! size sat at about twice the live heap. Two arenas are plenty for this app, and a periodic
//! trim hands the free tails back to the kernel.
//!
//! The trim thread wakes every [`TRIM_EVERY`] for as long as the process lives; `malloc_trim(0)`
//! walks every arena under its lock, a few milliseconds on a large heap, so the period is long
//! enough to be invisible to playback and short enough that memory freed by a scan or a big
//! decode is back with the kernel well before the user notices it. glibc only: other libcs and
//! platforms do not have the problem (see the `cfg` at the call site).

use std::time::Duration;

const M_ARENA_MAX: i32 = -8;
const TRIM_EVERY: Duration = Duration::from_secs(20);

unsafe extern "C" {
    fn mallopt(param: i32, value: i32) -> i32;
    fn malloc_trim(pad: usize) -> i32;
}

/// Caps the arena count and starts the trim thread; call before spawning other threads.
pub fn limit_arenas() {
    // SAFETY: plain glibc calls with valid arguments; `mallopt` is safe at any time.
    unsafe { mallopt(M_ARENA_MAX, 2) };
    let spawned = std::thread::Builder::new()
        .name("aulos-trim".into())
        .spawn(|| {
            loop {
                std::thread::sleep(TRIM_EVERY);
                // SAFETY: `malloc_trim` takes the arena locks itself.
                unsafe { malloc_trim(0) };
            }
        });
    if let Err(e) = spawned {
        log::warn!("cannot start the heap trim thread: {e}");
    }
}
