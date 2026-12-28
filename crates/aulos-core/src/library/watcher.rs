// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Filesystem watcher for the local music directories.

/// A browser page cannot watch the file system: no change is ever reported.
#[cfg(target_arch = "wasm32")]
pub fn watch_stream(
    _music_dirs: &[std::path::PathBuf],
) -> futures::stream::BoxStream<'static, Vec<std::path::PathBuf>> {
    futures::StreamExt::boxed(futures::stream::empty())
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::watch_stream;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use crate::task::channel_stream;
    use futures::stream::BoxStream;
    use futures::{SinkExt, StreamExt};
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::Notify;

    /// Quiet time after the last filesystem event before a batch is emitted.
    const DEBOUNCE: Duration = Duration::from_secs(2);

    /// Longest a batch may keep growing before it is emitted even though
    /// events are still arriving.
    const MAX_BATCH_AGE: Duration = Duration::from_secs(10);

    /// Watches `music_dirs` recursively with `notify::RecommendedWatcher` and
    /// yields the deduplicated, sorted set of changed paths once the filesystem
    /// has been quiet for two seconds. The watcher lives as long as the stream is
    /// polled; dropping the stream stops it.
    pub fn watch_stream(music_dirs: &[PathBuf]) -> BoxStream<'static, Vec<PathBuf>> {
        let music_dirs = music_dirs.to_vec();
        channel_stream(4, move |mut emitter| async move {
            use notify::{RecursiveMode, Watcher};

            // Changed paths are coalesced into a shared set and the consumer
            // is woken through `wake`. The watcher callback never blocks, so
            // the OS event queue cannot overflow while a slow consumer emits,
            // and memory is bounded by the number of distinct paths.
            let pending = Arc::new(Mutex::new(BTreeSet::<PathBuf>::new()));
            let wake = Arc::new(Notify::new());

            // Create watcher that records changed paths into the set.
            // IMPORTANT: Only react to content changes (Create/Modify/Remove),
            // NOT Access events. Reading files during scanning triggers Access
            // events which would create an infinite scan loop.
            let _watcher = {
                let pending = Arc::clone(&pending);
                let wake = Arc::clone(&wake);
                let roots = music_dirs.clone();
                let mut watcher = match notify::RecommendedWatcher::new(
                    move |result: Result<notify::Event, notify::Error>| {
                        if let Ok(event) = result {
                            use notify::EventKind;
                            // The OS dropped events: look through the folders
                            // again. Not one that is gone, which would read
                            // as all of its files having been deleted.
                            if event.need_rescan() {
                                pending
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .extend(roots.iter().filter(|r| r.is_dir()).cloned());
                                wake.notify_one();
                            }
                            match event.kind {
                                EventKind::Create(_)
                                | EventKind::Modify(_)
                                | EventKind::Remove(_) => {
                                    pending
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .extend(event.paths);
                                    wake.notify_one();
                                }
                                _ => {}
                            }
                        }
                    },
                    notify::Config::default(),
                ) {
                    Ok(w) => w,
                    Err(e) => {
                        tracing::error!("Failed to create filesystem watcher: {e}");
                        // Keep the future alive so the subscription ID is stable.
                        std::future::pending::<()>().await;
                        return;
                    }
                };

                for dir in &music_dirs {
                    if let Err(e) = watcher.watch(dir, RecursiveMode::Recursive) {
                        tracing::warn!("Failed to watch directory {}: {e}", dir.display());
                    }
                }

                watcher // keep alive
            };

            // Debounce loop: collect paths, wait for 2s of quiet, then emit.
            loop {
                // Wait for the first event.
                wake.notified().await;

                // Collect more events until 2 seconds of silence, or until
                // the batch is MAX_BATCH_AGE old (a long copy never goes quiet).
                let started = web_time::Instant::now();
                while started.elapsed() < MAX_BATCH_AGE
                    && crate::task::timeout(DEBOUNCE, wake.notified())
                        .await
                        .is_ok()
                {}

                let changed_paths: Vec<PathBuf> =
                    std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()))
                        .into_iter()
                        .collect();
                if changed_paths.is_empty() {
                    continue;
                }

                tracing::debug!(
                    "Filesystem watcher: {} changed paths after debounce",
                    changed_paths.len()
                );

                // The stream consumer is gone.
                if emitter.send(changed_paths).await.is_err() {
                    break;
                }
            }
        })
        .boxed()
    }
}
