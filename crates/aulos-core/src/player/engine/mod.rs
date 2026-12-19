// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The audio engine: symphonia (DSD-capable fork) decoding into a cpal output.
//!
//! One dedicated playback thread per [`playback_engine::PlaybackEngine::play`]
//! drives decode → gain → EQ → output. DSD files can be output via DoP (DSD-over-PCM)
//! on a single dedicated code path that never touches gain/volume/EQ/resampling
//! — that separation is what guarantees a DoP stream reaches the DAC
//! unprocessed instead of risking corruption from an accidental shared
//! mixing/DSP stage.

// The decoding half (symphonia, resampling, filters, fades) lives in the
// shared `playcore` crate. What drives a sound card (cpal, the playback
// thread) exists natively only; the browser's output is `local_backend`'s
// business.
#[cfg(not(target_arch = "wasm32"))]
pub mod context;
#[cfg(not(target_arch = "wasm32"))]
pub mod cpal_utils;
#[cfg(not(target_arch = "wasm32"))]
pub mod crossfade;
#[cfg(not(target_arch = "wasm32"))]
pub mod dop_output;
#[cfg(not(target_arch = "wasm32"))]
pub mod dsd_loop;
#[cfg(not(target_arch = "wasm32"))]
pub mod live;
#[cfg(not(target_arch = "wasm32"))]
pub mod lookahead;
#[cfg(not(target_arch = "wasm32"))]
pub mod output;
#[cfg(not(target_arch = "wasm32"))]
pub mod pcm_loop;
#[cfg(not(target_arch = "wasm32"))]
pub mod playback_engine;
#[cfg(not(target_arch = "wasm32"))]
pub mod sample_buffer;
#[cfg(not(target_arch = "wasm32"))]
pub mod source;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod thread;
