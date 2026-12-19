// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The sample queue read by cpal output callbacks.
//!
//! Pausing and stopping work on the cpal stream itself; a seek instead bumps
//! a flush generation so the callback discards the queued (old-position)
//! audio on its next period and the new position is audible at once, without
//! rebuilding the stream.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

/// How much of what an output was given the device has played, so the
/// controlling side can tell how far the speakers are behind the decoder.
#[derive(Default)]
pub struct OutputClock {
    /// Samples the callback has taken from the queue, published once per
    /// callback period.
    consumed: AtomicU64,
    /// The device's own delay from handing the callback its samples to
    /// playing them, as last reported by the callback (nanoseconds).
    latency_nanos: AtomicU64,
}

impl OutputClock {
    /// Samples the device callback has consumed so far.
    pub fn consumed(&self) -> u64 {
        self.consumed.load(Ordering::Acquire)
    }

    /// Delay between the callback taking a sample and it being heard.
    pub fn latency(&self) -> Duration {
        Duration::from_nanos(self.latency_nanos.load(Ordering::Relaxed))
    }

    /// Record the device's delay (from the callback's timestamps).
    pub fn set_latency(&self, latency: Duration) {
        self.latency_nanos.store(
            latency.as_nanos().min(u64::MAX as u128) as u64,
            Ordering::Relaxed,
        );
    }
}

/// A bounded sample buffer fed from a `SyncSender`/`Receiver` channel.
///
/// Used inside cpal output callbacks to decouple the decoder thread from the
/// real-time audio thread. When the current buffer is exhausted the next
/// chunk is pulled from the channel; if no data is available the buffer
/// produces silence (the `Default` value for `T`). This never blocks —
/// blocking inside a cpal callback is a correctness bug (glitches/crashes on
/// some backends).
pub struct SampleBuffer<T> {
    rx: Receiver<Vec<T>>,
    buffer: Vec<T>,
    pos: usize,
    /// Where exhausted chunks go instead of being freed in the callback.
    recycle: Option<SyncSender<Vec<T>>>,
    /// The output's seek generation, when it supports flushing (PCM only:
    /// dropping DoP frames mid-stream would break the DAC's marker lock).
    flush_gen: Option<Arc<AtomicU64>>,
    seen_gen: u64,
    /// Where consumed samples are counted (see [`OutputClock`]), with the
    /// count not yet published.
    clock: Option<Arc<OutputClock>>,
    taken: u64,
}

/// The producer's end of a [`SampleBuffer`]'s recycle channel: chunks the
/// callback has finished with, ready to be refilled. Freeing a 16-70 KB
/// chunk inside the realtime callback (possibly an `munmap`) is what the
/// channel avoids.
pub struct ChunkPool<T> {
    rx: Receiver<Vec<T>>,
}

/// A recycle channel holding up to `capacity` chunks: the sender goes to
/// [`SampleBuffer::with_recycle`], the pool stays with the producer. Size it
/// above the number of chunks in flight so the callback's `try_send` never
/// finds it full (and would have to free the chunk after all).
pub fn recycle_channel<T>(capacity: usize) -> (SyncSender<Vec<T>>, ChunkPool<T>) {
    let (tx, rx) = sync_channel(capacity);
    (tx, ChunkPool { rx })
}

impl<T: Copy> ChunkPool<T> {
    /// A chunk holding a copy of `samples`, reusing a recycled allocation
    /// when one is available.
    pub fn copy_of(&self, samples: &[T]) -> Vec<T> {
        let mut chunk = self.rx.try_recv().unwrap_or_default();
        chunk.clear();
        chunk.extend_from_slice(samples);
        chunk
    }
}

impl<T> ChunkPool<T> {
    /// Free the recycled chunks (on the calling thread), for a producer that
    /// does not reuse them, so the callback never finds the channel full.
    pub fn discard(&self) {
        while self.rx.try_recv().is_ok() {}
    }
}

impl<T: Default + Copy> SampleBuffer<T> {
    /// Create a new buffer backed by the receiving end of a `sync_channel`.
    pub fn new(rx: Receiver<Vec<T>>) -> Self {
        Self {
            rx,
            buffer: Vec::new(),
            pos: 0,
            recycle: None,
            flush_gen: None,
            seen_gen: 0,
            clock: None,
            taken: 0,
        }
    }

    /// Count the samples the callback consumes into `clock` (published by
    /// [`Self::poll_flush`], once per period).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<OutputClock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Hand exhausted chunks back through `recycle` (see [`recycle_channel`])
    /// instead of freeing them in the callback.
    #[must_use]
    pub fn with_recycle(mut self, recycle: SyncSender<Vec<T>>) -> Self {
        self.recycle = Some(recycle);
        self
    }

    /// Discard the queue whenever `flush_gen`, the output's seek generation,
    /// moves (see [`Self::poll_flush`]).
    #[must_use]
    pub fn with_flush(mut self, flush_gen: Arc<AtomicU64>) -> Self {
        self.seen_gen = flush_gen.load(Ordering::Acquire);
        self.flush_gen = Some(flush_gen);
        self
    }

    /// Drop the current chunk and everything still queued when the output's
    /// flush generation moved (a seek). Call once per callback period; the
    /// drain never blocks, and dropped chunks go to the recycle channel like
    /// spent ones.
    pub fn poll_flush(&mut self) {
        if self.taken > 0
            && let Some(clock) = &self.clock
        {
            clock.consumed.fetch_add(self.taken, Ordering::Release);
            self.taken = 0;
        }
        let Some(flush_gen) = &self.flush_gen else {
            return;
        };
        let generation = flush_gen.load(Ordering::Acquire);
        if generation == self.seen_gen {
            return;
        }
        self.seen_gen = generation;
        self.pos = 0;
        let current = std::mem::take(&mut self.buffer);
        self.recycle_chunk(current);
        while let Ok(queued) = self.rx.try_recv() {
            self.recycle_chunk(queued);
        }
    }

    /// Hands a finished chunk to the recycle channel, if any. Never blocks:
    /// a full channel gives the chunk back, which is then freed here as it
    /// would have been without it.
    fn recycle_chunk(&self, chunk: Vec<T>) {
        if let Some(recycle) = &self.recycle {
            let _ = recycle.try_send(chunk);
        }
    }

    /// Return the next sample, refilling from the channel when the current
    /// chunk is exhausted. Returns `T::default()` (silence) on underrun.
    #[inline]
    pub fn next_sample(&mut self) -> T {
        if self.pos >= self.buffer.len()
            && let Ok(new_samples) = self.rx.try_recv()
        {
            let spent = std::mem::replace(&mut self.buffer, new_samples);
            self.pos = 0;
            self.recycle_chunk(spent);
        }
        if self.pos < self.buffer.len() {
            let val = self.buffer[self.pos];
            self.pos += 1;
            self.taken += 1;
            val
        } else {
            T::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[test]
    fn the_clock_counts_samples_played_not_silence() {
        let (tx, rx) = sync_channel::<Vec<f32>>(1);
        let clock = Arc::new(OutputClock::default());
        let mut buf = SampleBuffer::new(rx).with_clock(clock.clone());
        tx.send(vec![1.0, 2.0, 3.0]).unwrap();
        for _ in 0..5 {
            buf.next_sample(); // three samples, then two underruns
        }
        assert_eq!(clock.consumed(), 0, "published only at the next period");
        buf.poll_flush();
        assert_eq!(clock.consumed(), 3);
    }

    #[test]
    fn underrun_yields_silence() {
        let (_tx, rx) = sync_channel::<Vec<f32>>(1);
        let mut buf = SampleBuffer::new(rx);
        assert_eq!(buf.next_sample(), 0.0);
    }

    #[test]
    fn drains_then_underruns() {
        let (tx, rx) = sync_channel::<Vec<i16>>(1);
        tx.send(vec![1, 2, 3]).unwrap();
        let mut buf = SampleBuffer::new(rx);
        assert_eq!(buf.next_sample(), 1);
        assert_eq!(buf.next_sample(), 2);
        assert_eq!(buf.next_sample(), 3);
        assert_eq!(buf.next_sample(), 0);
    }

    #[test]
    fn exhausted_chunks_come_back_for_reuse() {
        let (tx, rx) = sync_channel::<Vec<f32>>(2);
        let (recycle, pool) = recycle_channel::<f32>(4);
        let mut buf = SampleBuffer::new(rx).with_recycle(recycle);
        let first = pool.copy_of(&[1.0, 2.0]);
        let first_ptr = first.as_ptr();
        tx.send(first).unwrap();
        tx.send(vec![3.0]).unwrap();
        assert_eq!(buf.next_sample(), 1.0);
        assert_eq!(buf.next_sample(), 2.0);
        // Pulling the second chunk retires the first into the pool (behind
        // the empty chunk the buffer started with).
        assert_eq!(buf.next_sample(), 3.0);
        let _from_the_empty_start_chunk = pool.copy_of(&[0.0]);
        let reused = pool.copy_of(&[4.0, 5.0]);
        assert_eq!(reused, vec![4.0, 5.0]);
        assert_eq!(reused.as_ptr(), first_ptr, "the allocation was reused");
    }

    #[test]
    fn a_full_recycle_channel_never_blocks_the_callback() {
        let (tx, rx) = sync_channel::<Vec<f32>>(4);
        let (recycle, pool) = recycle_channel::<f32>(1);
        let mut buf = SampleBuffer::new(rx).with_recycle(recycle);
        for n in 0..4 {
            tx.send(vec![n as f32]).unwrap();
        }
        for n in 0..4 {
            assert_eq!(buf.next_sample(), n as f32);
        }
        pool.discard();
        assert!(pool.rx.try_recv().is_err());
    }

    #[test]
    fn refills_from_channel() {
        let (tx, rx) = sync_channel::<Vec<f32>>(2);
        tx.send(vec![1.0]).unwrap();
        tx.send(vec![2.0, 3.0]).unwrap();
        let mut buf = SampleBuffer::new(rx);
        assert_eq!(buf.next_sample(), 1.0);
        assert_eq!(buf.next_sample(), 2.0);
        assert_eq!(buf.next_sample(), 3.0);
    }

    #[test]
    fn flush_discards_current_and_queued_chunks() {
        let (tx, rx) = sync_channel::<Vec<f32>>(4);
        let generation = Arc::new(AtomicU64::new(0));
        let mut buf = SampleBuffer::new(rx).with_flush(generation.clone());
        tx.send(vec![1.0; 4]).unwrap();
        tx.send(vec![2.0; 4]).unwrap();
        assert_eq!(buf.next_sample(), 1.0);
        generation.fetch_add(1, Ordering::Release);
        buf.poll_flush();
        assert_eq!(buf.next_sample(), 0.0);
        tx.send(vec![3.0; 2]).unwrap();
        assert_eq!(buf.next_sample(), 3.0);
        assert_eq!(buf.next_sample(), 3.0);
        assert_eq!(buf.next_sample(), 0.0);
    }

    #[test]
    fn poll_without_a_flush_keeps_playing() {
        let (tx, rx) = sync_channel::<Vec<f32>>(2);
        let mut buf = SampleBuffer::new(rx);
        tx.send(vec![1.0, 2.0]).unwrap();
        buf.poll_flush();
        assert_eq!(buf.next_sample(), 1.0);
        buf.poll_flush();
        assert_eq!(buf.next_sample(), 2.0);
    }

    #[test]
    fn repeated_flushes_drain_each_time() {
        let (tx, rx) = sync_channel::<Vec<f32>>(4);
        let generation = Arc::new(AtomicU64::new(0));
        let mut buf = SampleBuffer::new(rx).with_flush(generation.clone());
        for value in [1.0, 2.0, 3.0] {
            tx.send(vec![value; 4]).unwrap();
            generation.fetch_add(1, Ordering::Release);
            buf.poll_flush();
            assert_eq!(buf.next_sample(), 0.0);
        }
        tx.send(vec![4.0]).unwrap();
        assert_eq!(buf.next_sample(), 4.0);
    }
}
