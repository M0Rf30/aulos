// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Encoder for the formats with no usable pure-Rust encoder (see
//! `super::encoder`'s module docs for why): shells out to an `ffmpeg`
//! binary, piping the decoded/resampled `f32le` interleaved PCM that
//! `transcode` feeds every other [`super::encoder::SampleSink`] to its stdin.
//! Piping keeps the one decode path (containers, DSD, CUE time ranges,
//! resampling) in charge of every format instead of forking a second "hand
//! ffmpeg the file" path.
//!
//! Finding ffmpeg: a path the user configured wins; otherwise `$PATH`, then
//! the folders a GUI app does not inherit in its environment (Homebrew,
//! `/usr/local`, winget/scoop/Program Files on Windows) and the folder next
//! to the executable. The binary found is probed once (`-version` and
//! `-encoders`) and the result cached, so the UI can say *which* encoder is
//! missing instead of a blanket "ffmpeg not found".

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, Mutex};

use super::ConvertError;
use super::dsp::Quantizer;
use super::encoder::{LossyOptions, Mp3Mode, OutputFormat, SampleSink, SinkSpec};

/// Whether this platform can run an external `ffmpeg` at all. A browser
/// page cannot start programs, and an Android app has no `ffmpeg` it could
/// start, so there the formats that need it are not offered.
pub const SUPPORTED: bool = cfg!(not(any(target_arch = "wasm32", target_os = "android")));

/// An `ffmpeg` binary that runs, and which of the encoders the converter
/// needs it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// The binary that was found.
    pub path: PathBuf,
    /// The first line of `ffmpeg -version`.
    pub version: String,
    pub mp3: bool,
    pub aac: bool,
    pub vorbis: bool,
    pub alac: bool,
}

impl Capabilities {
    /// Whether this ffmpeg can encode `format`.
    #[must_use]
    pub fn supports(&self, format: OutputFormat) -> bool {
        match format {
            OutputFormat::Mp3 => self.mp3,
            OutputFormat::Aac => self.aac,
            OutputFormat::OggVorbis => self.vorbis,
            OutputFormat::Alac => self.alac,
            _ => true,
        }
    }

    /// The `ffmpeg` encoder names `format` needs.
    #[must_use]
    pub fn encoder_name(format: OutputFormat) -> &'static str {
        match format {
            OutputFormat::Mp3 => "libmp3lame",
            OutputFormat::Aac => "aac",
            OutputFormat::OggVorbis => "libvorbis",
            OutputFormat::Alac => "alac",
            _ => "",
        }
    }

    fn parse(path: PathBuf, version: &str, encoders: &str) -> Self {
        let has = |name: &str| {
            encoders
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some(name))
        };
        Self {
            path,
            version: version.lines().next().unwrap_or_default().trim().to_owned(),
            mp3: has("libmp3lame"),
            aac: has("aac"),
            vorbis: has("libvorbis"),
            alac: has("alac"),
        }
    }
}

/// Probe results, keyed by the configured path (`None`: automatic search).
/// A missing entry means "not probed yet", which the UI must be able to tell
/// from "probed, not found" without ever triggering a probe itself.
static PROBES: LazyLock<Mutex<HashMap<Option<PathBuf>, Option<Capabilities>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Probes for ffmpeg and caches the result per `configured` path. Blocking
/// (it runs the binary twice): callers on the UI thread must run it inside
/// `spawn_blocking`; check [`cached`] first. Always `None` where
/// [`SUPPORTED`] is `false`.
pub fn detect(configured: Option<&Path>) -> Option<Capabilities> {
    if !SUPPORTED {
        return None;
    }
    if let Some(known) = cached(configured) {
        return known;
    }
    let found = candidates(configured)
        .into_iter()
        .find_map(|path| probe(&path));
    PROBES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(configured.map(Path::to_path_buf), found.clone());
    found
}

/// The result of a previous [`detect`] for `configured`: `None` when it has
/// not run yet, `Some(None)` when it ran and found no usable ffmpeg.
#[must_use]
pub fn cached(configured: Option<&Path>) -> Option<Option<Capabilities>> {
    PROBES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&configured.map(Path::to_path_buf))
        .cloned()
}

/// Drops the cached probe for `configured` so the next [`detect`] runs
/// again (after the user installed ffmpeg or changed the path).
pub fn forget(configured: Option<&Path>) {
    PROBES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&configured.map(Path::to_path_buf));
}

fn binary_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

/// Where to look, best first. A configured path (a file, or the folder that
/// holds the binary) is the only candidate: the user said which one to use.
fn candidates(configured: Option<&Path>) -> Vec<PathBuf> {
    if let Some(path) = configured {
        return vec![if path.is_dir() {
            path.join(binary_name())
        } else {
            path.to_path_buf()
        }];
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    // Resolved by the OS from `$PATH` when run.
    let mut list = vec![PathBuf::from(binary_name())];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.to_path_buf());
    }
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    } else if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
            if let Some(base) = std::env::var_os(var) {
                dirs.push(Path::new(&base).join("ffmpeg").join("bin"));
            }
        }
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(Path::new(&base).join("Microsoft/WinGet/Links"));
        }
        if let Some(base) = std::env::var_os("USERPROFILE") {
            dirs.push(Path::new(&base).join("scoop/shims"));
        }
        if let Some(base) = std::env::var_os("ChocolateyInstall") {
            dirs.push(Path::new(&base).join("bin"));
        }
    } else {
        dirs.extend(
            [
                "/usr/local/bin",
                "/snap/bin",
                "/var/lib/flatpak/exports/bin",
            ]
            .map(PathBuf::from),
        );
    }
    list.extend(dirs.into_iter().map(|dir| dir.join(binary_name())));
    list
}

/// A `Command` for `program` that does not flash a console window on
/// Windows.
#[cfg_attr(not(windows), allow(unused_mut))]
fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn run_text(path: &Path, args: &[&str]) -> Option<String> {
    let output = command(path)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn probe(path: &Path) -> Option<Capabilities> {
    let version = run_text(path, &["-hide_banner", "-version"])?;
    let encoders = run_text(path, &["-hide_banner", "-encoders"]).unwrap_or_default();
    Some(Capabilities::parse(path.to_path_buf(), &version, &encoders))
}

/// What [`encoder_args`] turns into an ffmpeg command line.
#[derive(Debug, Clone, Copy)]
pub struct EncodeParams<'a> {
    pub format: OutputFormat,
    pub out_path: &'a Path,
    pub channels: u16,
    pub sample_rate: u32,
    pub lossy: &'a LossyOptions,
    /// ALAC sample size: 16 or 24 (ignored by the other formats).
    pub alac_bits: u32,
}

/// The ffmpeg arguments that encode `f32le` PCM from stdin to `out_path`.
/// Pure so it can be tested without a binary.
#[must_use]
pub fn encoder_args(p: &EncodeParams<'_>) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));
    push(&["-hide_banner", "-loglevel", "error", "-nostats", "-y"]);
    push(&["-f", "f32le", "-ar", &p.sample_rate.to_string()]);
    push(&["-ac", &p.channels.to_string(), "-i", "-"]);
    // The PCM is the whole story: nothing from stdin is metadata, and tags
    // are written afterwards by the tagger.
    push(&["-map_metadata", "-1", "-vn"]);

    match p.format {
        OutputFormat::Mp3 => {
            push(&["-c:a", "libmp3lame"]);
            match p.lossy.mp3_mode {
                Mp3Mode::Vbr(q) => push(&["-q:a", &q.to_string()]),
                Mp3Mode::Cbr(kbps) => push(&["-b:a", &format!("{kbps}k")]),
            }
            push(&["-f", "mp3"]);
        }
        OutputFormat::Aac => {
            push(&[
                "-c:a",
                "aac",
                "-b:a",
                &format!("{}k", p.lossy.aac_bitrate_kbps),
            ]);
            push(&["-movflags", "+faststart", "-f", "ipod"]);
        }
        OutputFormat::OggVorbis => {
            push(&[
                "-c:a",
                "libvorbis",
                "-q:a",
                &p.lossy.vorbis_quality.to_string(),
            ]);
            push(&["-f", "ogg"]);
        }
        OutputFormat::Alac => {
            // `alac` defaults to 24 bits whatever the input: ask for the depth
            // the user chose, explicitly.
            let fmt = if p.alac_bits <= 16 { "s16p" } else { "s32p" };
            push(&["-c:a", "alac", "-sample_fmt", fmt]);
            push(&["-movflags", "+faststart", "-f", "ipod"]);
        }
        _ => unreachable!("encoder_args is only called for requires_ffmpeg formats"),
    }
    // A relative path starting with '-' would be parsed as an option.
    if p.out_path.is_relative() && p.out_path.to_string_lossy().starts_with('-') {
        args.push(Path::new(".").join(p.out_path).into_os_string());
    } else {
        args.push(p.out_path.as_os_str().to_owned());
    }
    args
}

/// Spawns ffmpeg to encode `spec.format` (one of
/// [`OutputFormat::requires_ffmpeg`]'s formats) to `spec.path`, ready to
/// receive interleaved `f32le` PCM through [`SampleSink::write`].
pub fn spawn_encoder(spec: &SinkSpec<'_>) -> Result<FfmpegSink, ConvertError> {
    let Some(caps) = detect(spec.ffmpeg) else {
        return Err(ConvertError::Encode(match spec.ffmpeg {
            Some(path) => format!("ffmpeg was not found at {}", path.display()),
            None => "ffmpeg is required for this output format but was not found".to_owned(),
        }));
    };
    if !caps.supports(spec.format) {
        return Err(ConvertError::Encode(format!(
            "{} has no {} encoder, which .{} output needs",
            caps.path.display(),
            Capabilities::encoder_name(spec.format),
            spec.format.extension(),
        )));
    }

    let alac_bits = spec.flac.bit_depth.resolve(spec.source_bits).min(24);
    let params = EncodeParams {
        format: spec.format,
        out_path: spec.path,
        channels: spec.channels,
        sample_rate: spec.sample_rate,
        lossy: &spec.lossy,
        alac_bits,
    };
    let mut child = command(&caps.path)
        .args(encoder_args(&params))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ConvertError::Encode(format!("failed to spawn ffmpeg: {e}")))?;
    let stdin = child.stdin.take();
    let mut stderr = child.stderr.take();

    // Drained on a background thread: a verbose ffmpeg filling the stderr
    // pipe while nothing reads it would block it from reading our PCM (a
    // classic two-pipe deadlock). The text is also what a failure reports.
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_string(&mut buf);
        }
        buf
    });

    // ALAC is lossless: the sample values it stores are decided here (with
    // the same quantizer and dither as every other fixed-point output), then
    // handed over as exactly representable floats.
    let quantizer = (spec.format == OutputFormat::Alac)
        .then(|| (Quantizer::new(alac_bits, spec.dither), alac_bits));

    Ok(FfmpegSink {
        child,
        stdin,
        stderr_thread: Some(stderr_thread),
        finished: false,
        quantizer,
        bytes: Vec::new(),
    })
}

/// [`SampleSink`] that pipes interleaved `f32le` PCM to an ffmpeg child
/// process's stdin. Dropping it without calling [`SampleSink::finish`]
/// (cancellation, an error elsewhere) kills the child.
pub struct FfmpegSink {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    stderr_thread: Option<std::thread::JoinHandle<String>>,
    /// Set once the child has been waited on, so `Drop` leaves it alone.
    finished: bool,
    /// Pre-quantization to the lossless depth (bits), for ALAC.
    quantizer: Option<(Quantizer, u32)>,
    /// Reused serialization buffer.
    bytes: Vec<u8>,
}

impl FfmpegSink {
    fn stderr_text(&mut self) -> String {
        self.stderr_thread
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default()
    }
}

impl SampleSink for FfmpegSink {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError> {
        self.bytes.clear();
        self.bytes.reserve(interleaved.len() * 4);
        match self.quantizer.as_mut() {
            Some((quantizer, bits)) => {
                let scale = f64::from(1u32 << (*bits - 1));
                for &sample in interleaved {
                    // `bits` <= 24: the quotient is exact in an f32.
                    let exact = (f64::from(quantizer.quantize(sample)) / scale) as f32;
                    self.bytes.extend_from_slice(&exact.to_le_bytes());
                }
            }
            None => {
                for &sample in interleaved {
                    self.bytes.extend_from_slice(&sample.to_le_bytes());
                }
            }
        }
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(ConvertError::Encode(
                "ffmpeg stdin is unexpectedly closed".to_owned(),
            ));
        };
        if let Err(e) = stdin.write_all(&self.bytes) {
            // ffmpeg most likely died early (broken pipe); its stderr holds
            // the real reason.
            self.stdin = None;
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.finished = true;
            let detail = self.stderr_text();
            let detail = detail.trim();
            return Err(ConvertError::Encode(if detail.is_empty() {
                format!("writing PCM to ffmpeg failed: {e}")
            } else {
                format!("writing PCM to ffmpeg failed: {e}: {detail}")
            }));
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), ConvertError> {
        // Closing stdin is ffmpeg's EOF: it flushes and exits.
        self.stdin = None;
        let status = self
            .child
            .wait()
            .map_err(|e| ConvertError::Encode(format!("waiting for ffmpeg failed: {e}")))?;
        self.finished = true;
        let stderr_output = self.stderr_text();
        if !status.success() {
            let detail = stderr_output.trim();
            return Err(ConvertError::Encode(if detail.is_empty() {
                format!("ffmpeg exited with {status}")
            } else {
                format!("ffmpeg exited with {status}: {detail}")
            }));
        }
        Ok(())
    }
}

impl Drop for FfmpegSink {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(format: OutputFormat, lossy: &LossyOptions, alac_bits: u32) -> Vec<String> {
        encoder_args(&EncodeParams {
            format,
            out_path: Path::new("/out/x.part"),
            channels: 2,
            sample_rate: 44_100,
            lossy,
            alac_bits,
        })
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
    }

    fn has(args: &[String], pair: [&str; 2]) -> bool {
        args.windows(2).any(|w| w == pair)
    }

    #[test]
    fn mp3_vbr_uses_q_a_flag() {
        let lossy = LossyOptions {
            mp3_mode: Mp3Mode::Vbr(0),
            ..LossyOptions::default()
        };
        let args = args(OutputFormat::Mp3, &lossy, 16);
        assert!(has(&args, ["-c:a", "libmp3lame"]));
        assert!(has(&args, ["-q:a", "0"]));
        assert!(has(&args, ["-f", "mp3"]));
        assert!(!args.iter().any(|a| a == "-b:a"));
    }

    #[test]
    fn mp3_cbr_uses_b_a_flag_in_kbps() {
        let lossy = LossyOptions {
            mp3_mode: Mp3Mode::Cbr(320),
            ..LossyOptions::default()
        };
        let args = args(OutputFormat::Mp3, &lossy, 16);
        assert!(has(&args, ["-b:a", "320k"]));
        assert!(!args.iter().any(|a| a == "-q:a"));
    }

    #[test]
    fn aac_uses_native_aac_codec_bitrate_and_faststart() {
        let lossy = LossyOptions {
            aac_bitrate_kbps: 256,
            ..LossyOptions::default()
        };
        let args = args(OutputFormat::Aac, &lossy, 16);
        assert!(has(&args, ["-c:a", "aac"]));
        assert!(has(&args, ["-b:a", "256k"]));
        assert!(has(&args, ["-movflags", "+faststart"]));
        assert!(has(&args, ["-f", "ipod"]));
    }

    #[test]
    fn vorbis_uses_libvorbis_and_q_a_quality() {
        let lossy = LossyOptions {
            vorbis_quality: 8.0,
            ..LossyOptions::default()
        };
        let args = args(OutputFormat::OggVorbis, &lossy, 16);
        assert!(has(&args, ["-c:a", "libvorbis"]));
        assert!(has(&args, ["-q:a", "8"]));
        assert!(has(&args, ["-f", "ogg"]));
    }

    #[test]
    fn alac_asks_for_the_chosen_depth() {
        let lossy = LossyOptions::default();
        let sixteen = args(OutputFormat::Alac, &lossy, 16);
        assert!(has(&sixteen, ["-c:a", "alac"]));
        assert!(has(&sixteen, ["-sample_fmt", "s16p"]));
        assert!(!sixteen.iter().any(|a| a == "-b:a" || a == "-q:a"));
        assert!(has(
            &args(OutputFormat::Alac, &lossy, 24),
            ["-sample_fmt", "s32p"]
        ));
    }

    #[test]
    fn input_description_matches_the_stream_and_output_comes_last() {
        let args = args(OutputFormat::Mp3, &LossyOptions::default(), 16);
        assert!(has(&args, ["-f", "f32le"]));
        assert!(has(&args, ["-ar", "44100"]));
        assert!(has(&args, ["-ac", "2"]));
        assert_eq!(args.last().map(String::as_str), Some("/out/x.part"));
    }

    #[test]
    fn a_dash_leading_relative_output_is_not_an_option() {
        let lossy = LossyOptions::default();
        let args = encoder_args(&EncodeParams {
            format: OutputFormat::Mp3,
            out_path: Path::new("-evil.mp3"),
            channels: 2,
            sample_rate: 44_100,
            lossy: &lossy,
            alac_bits: 16,
        });
        // Joined with the platform's separator: `.\-evil.mp3` is as good for ffmpeg on Windows.
        assert_eq!(
            args.last().unwrap(),
            Path::new(".").join("-evil.mp3").as_os_str()
        );
    }

    #[test]
    fn capabilities_are_read_from_the_encoder_list() {
        let encoders = " V....D a64multi             Multicolor charset for Commodore 64\n \
                        A....D aac                   AAC (Advanced Audio Coding)\n \
                        A....D libmp3lame            libmp3lame MP3 (MPEG audio layer 3)\n \
                        A....D alac                  ALAC (Apple Lossless Audio Codec)\n";
        let caps = Capabilities::parse(
            PathBuf::from("/usr/bin/ffmpeg"),
            "ffmpeg version 7.1\nbuilt with gcc",
            encoders,
        );
        assert_eq!(caps.version, "ffmpeg version 7.1");
        assert!(caps.supports(OutputFormat::Mp3));
        assert!(caps.supports(OutputFormat::Aac));
        assert!(caps.supports(OutputFormat::Alac));
        assert!(!caps.supports(OutputFormat::OggVorbis));
        assert!(caps.supports(OutputFormat::Flac));
    }

    #[test]
    fn a_configured_folder_resolves_to_the_binary_inside() {
        let dir = std::env::temp_dir();
        assert_eq!(candidates(Some(&dir)), vec![dir.join(binary_name())]);
        let file = dir.join("my-ffmpeg");
        assert_eq!(candidates(Some(&file)), vec![file]);
    }

    #[test]
    fn a_bad_configured_path_is_cached_as_not_found() {
        let bogus = std::env::temp_dir().join("aulos-no-such-ffmpeg");
        assert_eq!(cached(Some(&bogus)), None);
        assert_eq!(detect(Some(&bogus)), None);
        assert_eq!(cached(Some(&bogus)), Some(None));
        forget(Some(&bogus));
        assert_eq!(cached(Some(&bogus)), None);
    }

    /// Encodes a second of sine through the real sink and probes the result.
    fn encode_probe(
        format: OutputFormat,
        rate: u32,
        bits: super::super::encoder::FlacBitDepth,
    ) -> Option<super::super::SourceInfo> {
        detect(None)?;
        let dir = std::env::temp_dir().join(format!(
            "aulos-ffmpeg-{format:?}-{rate}-{bits:?}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.part");
        let spec = SinkSpec {
            format,
            path: &path,
            channels: 2,
            sample_rate: rate,
            input_rate: rate,
            source_bits: Some(16),
            flac: super::super::encoder::FlacOptions {
                bit_depth: bits,
                ..Default::default()
            },
            lossy: LossyOptions::default(),
            dither: false,
            ffmpeg: None,
        };
        let mut sink = super::super::encoder::create_sink(&spec).unwrap();
        let tone: Vec<f32> = (0..rate * 2)
            .map(|i| (i as f32 * 0.05).sin() * 0.4)
            .collect();
        sink.write(&tone).unwrap();
        sink.finish().unwrap();
        let named = dir.join(format!("out.{}", format.extension()));
        std::fs::rename(&path, &named).unwrap();
        let info = super::super::SourceInfo::probe(&named, super::super::JobKind::Convert);
        std::fs::remove_dir_all(&dir).ok();
        info
    }

    #[test]
    fn alac_really_is_16_or_24_bit_as_asked() {
        use super::super::encoder::FlacBitDepth;
        let Some(sixteen) = encode_probe(OutputFormat::Alac, 44_100, FlacBitDepth::Bits16) else {
            eprintln!("skipping: no ffmpeg");
            return;
        };
        assert_eq!(sixteen.bit_depth, Some(16));
        let twenty_four = encode_probe(OutputFormat::Alac, 48_000, FlacBitDepth::Bits24).unwrap();
        assert_eq!(twenty_four.bit_depth, Some(24));
        assert_eq!(twenty_four.sample_rate, Some(48_000));
    }

    #[test]
    fn mp3_keeps_the_rate_it_is_given() {
        use super::super::encoder::FlacBitDepth;
        let Some(info) = encode_probe(OutputFormat::Mp3, 32_000, FlacBitDepth::Auto) else {
            eprintln!("skipping: no ffmpeg");
            return;
        };
        assert_eq!(info.sample_rate, Some(32_000));
    }
}
