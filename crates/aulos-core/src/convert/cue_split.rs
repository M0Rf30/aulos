// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Splits the audio a CUE sheet describes into one tagged output per track.
//!
//! The tracks are independent, so several are encoded at once, each by its own
//! decoder. The job is all or nothing: every track is encoded to a hidden
//! file first, and only when all are done and tagged (with the album's
//! loudness, if that is being measured) do they get their names. A failure,
//! or a cancel, anywhere leaves nothing behind.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use tagcore::Metadata;

use super::dsp::{LoudnessMeter, replaygain_db};
use super::fs;
use super::naming::NameFields;
use super::pipeline::{Ctx, Done, Unit, encode, finalize};
use super::settings::GainMode;
use super::source::CueSource;
use super::source_audio::Facts;
use super::tagging::{self, GainTags};
use super::transcode::{Position, Window};
use super::{ConvertError, cue};
use crate::fl;

/// The most tracks encoded at once.
const MAX_WORKERS: usize = 8;

/// A track's name when neither the sheet nor the file's tags give one.
fn untitled(number: u32) -> String {
    format!("Track {number:02}")
}

/// One output of the split, ready to be encoded.
struct Planned {
    window: Window,
    facts: Facts,
    audio: usize,
    fields: NameFields,
    tags: Metadata,
    /// 0 for the hidden audio before track 1.
    number: u32,
    /// How much of the job's progress this track is.
    weight: f64,
}

/// Splits the sheet at the job's source.
pub(super) fn run(ctx: &Ctx<'_>) -> Result<(), ConvertError> {
    let settings = ctx.settings;
    let options = &settings.options;
    let cue = CueSource::load(&ctx.job.source)?;
    for (file, path) in cue.sheet.files.iter().zip(&cue.audio) {
        if !fs::exists(path) {
            return Err(ConvertError::Cue(format!(
                "the audio file {} is missing",
                file.name
            )));
        }
    }
    let facts: Vec<Facts> = cue.audio.iter().map(|p| Facts::probe(p)).collect();
    // Release-level tags of each audio file (so every track carries the
    // album, genre, date, MBIDs, cover art the sheet itself lacks).
    let album: Vec<Option<Metadata>> = cue.audio.iter().map(|p| tagging::album_tags(p)).collect();

    let plan = cue.sheet.plan(options.pregap);
    let units: Vec<Planned> = plan
        .iter()
        .map(|segment| {
            let sheet_tags = cue.sheet.track_tags(segment);
            let mut named = album[segment.file].clone().unwrap_or_default();
            for (key, values) in sheet_tags.iter() {
                named.set_all(key, values.iter().cloned());
            }
            let number = segment
                .track
                .map_or(0, |t| cue.sheet.files[segment.file].tracks[t].number);
            let audio_stem = cue.audio[segment.file]
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("track");
            let mut fields = NameFields::from_tags(Some(&named), audio_stem);
            if segment.track.is_none() {
                fields.track = Some(0);
                if fields.title.is_empty() || fields.title == audio_stem {
                    fields.title = fl!("converter-hidden-track");
                }
                named.set(tagcore::keys::TITLE, fields.title.as_str());
            } else if fields.title.is_empty() {
                fields.title = untitled(number);
            }
            let tags = if settings.copy_tags {
                let mut tags = named;
                tagging::apply_cover_mode(&mut tags, options.cover);
                tags
            } else {
                sheet_tags
            };
            let seconds = |frames: u64| frames as f64 / cue::FRAMES_PER_SECOND as f64;
            let weight = match segment.end {
                Some(end) => seconds(end - segment.start),
                None => facts[segment.file]
                    .seconds
                    .map_or(1.0, |total| (total - seconds(segment.start)).max(1.0)),
            };
            Planned {
                window: Window {
                    start: Position::Cd(segment.start),
                    end: segment.end.map(Position::Cd),
                },
                facts: facts[segment.file],
                audio: segment.file,
                fields,
                tags,
                number,
                weight: weight.max(0.001),
            }
        })
        .collect();

    let total = units.len();
    ctx.job
        .cue_total
        .store(u32::try_from(total).unwrap_or(u32::MAX), Ordering::Relaxed);
    let weight_sum: f64 = units.iter().map(|u| u.weight).sum();
    let permille: Vec<AtomicU32> = (0..total).map(|_| AtomicU32::new(0)).collect();
    let report = |i: usize, p: u32| {
        permille[i].store(p, Ordering::Relaxed);
        let done: f64 = units
            .iter()
            .zip(&permille)
            .map(|(u, p)| u.weight * f64::from(p.load(Ordering::Relaxed)))
            .sum();
        ctx.set_progress((done / weight_sum) as u32);
    };

    let next = AtomicUsize::new(0);
    let finished = AtomicU32::new(0);
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Done>>> = Mutex::new((0..total).map(|_| None).collect());
    let error: Mutex<Option<ConvertError>> = Mutex::new(None);

    let work = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= total || failed.load(Ordering::Relaxed) {
                break;
            }
            let unit = &units[i];
            let source_gain = album[unit.audio]
                .as_ref()
                .map(GainTags::read)
                .unwrap_or_default();
            let encoded = encode(
                ctx,
                &Unit {
                    sources: &cue.audio,
                    source: &cue.audio[unit.audio],
                    window: unit.window,
                    facts: unit.facts,
                    fields: unit.fields.clone(),
                    tags: Some(unit.tags.clone()),
                    track: Some(unit.number),
                    seq: ctx.next_seq(),
                    source_gain,
                    prefer_album: true,
                },
                &|p| report(i, p),
            );
            match encoded {
                Ok(done) => {
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)[i] = done;
                    ctx.job.cue_track.store(
                        finished.fetch_add(1, Ordering::Relaxed) + 1,
                        Ordering::Relaxed,
                    );
                }
                Err(e) => {
                    let mut slot = error
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    // A real failure outranks the cancels it causes in the other workers.
                    if slot.is_none() || matches!(slot.as_ref(), Some(ConvertError::Cancelled)) {
                        *slot = Some(e);
                    }
                    failed.store(true, Ordering::Relaxed);
                    // Stop the other workers' encodes at their next chunk.
                    ctx.job.cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
    };
    let workers = workers(total);
    if workers <= 1 {
        work();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(work);
            }
        });
    }
    if let Some(e) = error.into_inner().unwrap_or_default() {
        return Err(e);
    }
    let mut done: Vec<Done> = results
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect();

    // An album gain measured from only some of its tracks (the rest were
    // skipped) would be wrong.
    if options.gain == GainMode::Scan && done.len() == total {
        album_loudness(&mut done, ctx.settings.format);
    }
    for done in done {
        finalize(ctx, done)?;
    }
    Ok(())
}

/// Threads to encode `tracks` with.
fn workers(tracks: usize) -> usize {
    if cfg!(target_arch = "wasm32") {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(2, std::num::NonZeroUsize::get)
        .clamp(1, tracks.clamp(1, MAX_WORKERS))
}

/// Adds the album's ReplayGain (the loudness of all the tracks together) to
/// the tags of every measured track.
fn album_loudness(done: &mut [Done], format: super::OutputFormat) {
    let meters: Vec<&LoudnessMeter> = done
        .iter()
        .filter_map(|d| d.measured.as_ref().map(|m| &m.meter))
        .collect();
    let Some(album_lufs) = LoudnessMeter::combined_lufs(&meters) else {
        return;
    };
    let album_peak = done
        .iter()
        .filter_map(|d| d.measured.as_ref().and_then(|m| m.gain.track_peak))
        .fold(0.0, f64::max);
    for d in done {
        let (Some(measured), Some(tags)) = (&d.measured, &mut d.tags) else {
            continue;
        };
        let gain = GainTags {
            album_gain: Some(replaygain_db(album_lufs)),
            album_peak: Some(album_peak),
            ..measured.gain
        };
        tagging::set_gain_tags(tags, format, &gain);
    }
}
