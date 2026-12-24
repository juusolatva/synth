//! Audio device I/O: host and device selection, stream setup, and the cpal
//! callback that drives the engine. This is the only crate that depends on
//! cpal (PLAN.md 2.6).
//!
//! Host choice on Linux: cpal's default host prefers native PipeWire (built
//! with the `pipewire` feature) and falls back to ALSA. `--host alsa` or
//! `--host pipewire` overrides it.

mod devices;
pub mod midi;
mod render;

use std::time::Instant;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind, FromSample, I24, OutputStreamTimestamp, SampleFormat,
    SizedSample, StreamConfig, SupportedStreamConfig,
};
pub use devices::{DeviceEntry, available_hosts, enumerate, list_devices};
use devices::{buffer_range, device_label, select_output};
use render::{MAX_CHUNK_FRAMES, render_callback};

use engine::{Engine, EngineConfig, EngineHandle, EngineShared, StreamErrorCode};

/// Requested device buffer when the device allows it (PLAN.md 11.11).
pub const DEFAULT_BUFFER_FRAMES: u32 = 256;

/// What to open. `None` means "the default".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputOptions {
    /// Host name as cpal spells it, case-insensitive: `pipewire`, `alsa`, `jack`.
    pub host: Option<String>,
    /// Device id as printed by [`list_devices`].
    pub device: Option<String>,
    /// Requested buffer size in frames; `None` tries [`DEFAULT_BUFFER_FRAMES`].
    pub buffer_frames: Option<u32>,
}

/// What was actually opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    pub host: String,
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: String,
    /// Fixed frame count, or `None` when the host picks it.
    pub buffer_frames: Option<u32>,
    /// The frame count that was asked for. When it differs from
    /// `buffer_frames` the device could not honour it.
    pub requested_buffer_frames: Option<u32>,
}

impl std::fmt::Display for StreamInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let buffer = match (self.buffer_frames, self.requested_buffer_frames) {
            (Some(n), _) => n.to_string(),
            (None, Some(n)) => format!("default (requested {n} unsupported)"),
            (None, None) => "default".to_owned(),
        };
        write!(
            f,
            "{} · {} · {} Hz · {} ch · {} · buffer {}",
            self.host, self.device, self.sample_rate, self.channels, self.sample_format, buffer
        )
    }
}

/// A running output stream. Audio stops when this is dropped.
pub struct AudioOutput {
    stream: cpal::Stream,
    info: StreamInfo,
}

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOutput")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl AudioOutput {
    #[must_use]
    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    /// Pauses the device stream (the engine keeps its state).
    pub fn pause(&self) -> Result<(), AudioError> {
        self.stream
            .pause()
            .map_err(|e| AudioError::new("pause stream", e))
    }
}

/// Opening or running the device failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioError {
    pub context: &'static str,
    pub message: String,
    /// The cpal error kind, when the failure came from cpal.
    pub kind: Option<ErrorKind>,
}

impl AudioError {
    fn new(context: &'static str, err: impl std::fmt::Display) -> Self {
        Self {
            context,
            message: err.to_string(),
            kind: None,
        }
    }

    fn from_cpal(context: &'static str, err: &cpal::Error) -> Self {
        Self {
            context,
            message: err.to_string(),
            kind: Some(err.kind()),
        }
    }
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.context, self.message)
    }
}

impl std::error::Error for AudioError {}

/// What the error callback does with a cpal error kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorAction {
    /// Count it, never a stream error.
    Xrun,
    /// Store it in the shared stream-error flag.
    Set(StreamErrorCode),
}

/// Allowlist (spec B2): only `DeviceNotAvailable` and `StreamInvalidated`
/// (also for `HostUnavailable`) are fatal; everything else is informational.
pub(crate) fn classify_error(kind: ErrorKind) -> ErrorAction {
    let code = match kind {
        ErrorKind::Xrun => return ErrorAction::Xrun,
        ErrorKind::DeviceChanged => StreamErrorCode::DeviceChanged,
        ErrorKind::DeviceNotAvailable => StreamErrorCode::DeviceNotAvailable,
        ErrorKind::StreamInvalidated | ErrorKind::HostUnavailable => {
            StreamErrorCode::StreamInvalidated
        }
        ErrorKind::RealtimeDenied | ErrorKind::ResourceExhausted => StreamErrorCode::RealtimeDenied,
        _ => StreamErrorCode::Other,
    };
    ErrorAction::Set(code)
}

/// Buffer sizes to try in order. A size inside the reported range (or any size
/// when the range is unknown) is tried first and `Default` is the fallback.
/// A request of 0 frames is never valid, so it goes straight to `Default`.
pub(crate) fn buffer_plan(range: Option<(u32, u32)>, requested: u32) -> Vec<BufferSize> {
    if requested == 0 {
        return vec![BufferSize::Default];
    }
    match range {
        Some((min, max)) if !(min..=max).contains(&requested) => vec![BufferSize::Default],
        _ => vec![BufferSize::Fixed(requested), BufferSize::Default],
    }
}

/// Frames from a data callback to the moment its first sample is heard, as the
/// host predicts it. 0 if the host does not say (or puts playback before the
/// callback). No allocation: this runs in the data callback.
fn latency_frames(at: OutputStreamTimestamp, sample_rate: u32) -> u32 {
    let delay = at.playback.saturating_duration_since(at.callback);
    // A float cast saturates.
    (delay.as_secs_f64() * f64::from(sample_rate)).round() as u32
}

/// Opens the output device, builds an [`Engine`] at the device's sample rate,
/// moves it into the audio callback and starts the stream.
pub fn open(opts: &OutputOptions) -> Result<(AudioOutput, EngineHandle), AudioError> {
    open_engine(opts, |sample_rate| {
        Engine::new(EngineConfig { sample_rate })
    })
}

/// Like [`open`], but the caller builds the engine for the device's sample
/// rate. `make_engine` runs once per build attempt: the engine moves into the
/// data callback and is lost when cpal rejects the configuration.
pub fn open_engine(
    opts: &OutputOptions,
    mut make_engine: impl FnMut(u32) -> (Engine, EngineHandle),
) -> Result<(AudioOutput, EngineHandle), AudioError> {
    let (host, device) = select_output(opts)?;
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::from_cpal("query device config", &e))?;
    if supported.channels() == 0 {
        return Err(AudioError::new(
            "open device",
            "device reports zero output channels",
        ));
    }
    let requested = opts.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES);
    let plan = buffer_plan(buffer_range(&supported), requested);
    let target = Target {
        device: &device,
        supported: &supported,
    };
    let (stream, handle, buffer_frames) = build_with_plan(&target, &plan, &mut make_engine)?;
    stream
        .play()
        .map_err(|e| AudioError::from_cpal("start stream", &e))?;

    let info = StreamInfo {
        host: host.id().name().to_owned(),
        device: device_label(&device),
        sample_rate: supported.sample_rate(),
        channels: supported.channels(),
        sample_format: supported.sample_format().to_string(),
        buffer_frames,
        requested_buffer_frames: Some(requested),
    };
    Ok((AudioOutput { stream, info }, handle))
}

/// The device and its default configuration.
struct Target<'a> {
    device: &'a Device,
    supported: &'a SupportedStreamConfig,
}

/// Tries the planned buffer sizes in order. Only `UnsupportedConfig` moves on
/// to the next size; any other error is returned at once.
fn build_with_plan(
    target: &Target<'_>,
    plan: &[BufferSize],
    make_engine: &mut impl FnMut(u32) -> (Engine, EngineHandle),
) -> Result<(cpal::Stream, EngineHandle, Option<u32>), AudioError> {
    let mut last_error = None;
    for &size in plan {
        let (engine, handle) = make_engine(target.supported.sample_rate());
        match build_stream(target, size, engine, &handle) {
            Ok(stream) => {
                let frames = match size {
                    BufferSize::Fixed(n) => Some(n),
                    BufferSize::Default => None,
                };
                return Ok((stream, handle, frames));
            }
            Err(e) if e.kind == Some(ErrorKind::UnsupportedConfig) => last_error = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last_error.unwrap_or_else(|| AudioError::new("build stream", "no buffer size to try")))
}

fn build_stream(
    target: &Target<'_>,
    size: BufferSize,
    engine: Engine,
    handle: &EngineHandle,
) -> Result<cpal::Stream, AudioError> {
    let config = StreamConfig {
        channels: target.supported.channels(),
        sample_rate: target.supported.sample_rate(),
        buffer_size: size,
    };
    let shared = std::sync::Arc::clone(&handle.shared);
    let device = target.device;
    match target.supported.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, engine, shared),
        SampleFormat::F64 => build::<f64>(device, config, engine, shared),
        SampleFormat::I32 => build::<i32>(device, config, engine, shared),
        SampleFormat::I24 => build::<I24>(device, config, engine, shared),
        SampleFormat::I16 => build::<i16>(device, config, engine, shared),
        SampleFormat::I8 => build::<i8>(device, config, engine, shared),
        SampleFormat::U32 => build::<u32>(device, config, engine, shared),
        SampleFormat::U16 => build::<u16>(device, config, engine, shared),
        SampleFormat::U8 => build::<u8>(device, config, engine, shared),
        other => Err(AudioError::new(
            "open device",
            format!("unsupported sample format {other}"),
        )),
    }
}

fn build<T>(
    device: &Device,
    config: StreamConfig,
    mut engine: Engine,
    shared: std::sync::Arc<EngineShared>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let sample_rate = config.sample_rate as f32;
    let mut scratch = vec![0.0f32; MAX_CHUNK_FRAMES * 2];
    let err_shared = std::sync::Arc::clone(&shared);

    let device_rate = config.sample_rate;
    let data_fn = move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
        let start = Instant::now();
        shared.publish_output_latency(latency_frames(info.timestamp(), device_rate));
        let frames = render_callback(&mut engine, &mut scratch, data, channels);
        if frames > 0 {
            let budget = frames as f32 / sample_rate;
            shared.publish_cpu_load(start.elapsed().as_secs_f32() / budget);
        }
    };
    // Runs on a host thread. Only atomics here: no allocation, no locking.
    let err_fn = move |err: cpal::Error| match classify_error(err.kind()) {
        ErrorAction::Xrun => err_shared.note_xrun(),
        ErrorAction::Set(code) => err_shared.set_stream_error(code),
    };
    device
        .build_output_stream(config, data_fn, err_fn, None)
        .map_err(|e| AudioError::from_cpal("build stream", &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_error_table() {
        use ErrorAction::{Set, Xrun};
        use StreamErrorCode as C;
        let table = [
            (ErrorKind::Xrun, Xrun),
            (ErrorKind::DeviceChanged, Set(C::DeviceChanged)),
            (ErrorKind::DeviceNotAvailable, Set(C::DeviceNotAvailable)),
            (ErrorKind::StreamInvalidated, Set(C::StreamInvalidated)),
            (ErrorKind::HostUnavailable, Set(C::StreamInvalidated)),
            (ErrorKind::RealtimeDenied, Set(C::RealtimeDenied)),
            (ErrorKind::ResourceExhausted, Set(C::RealtimeDenied)),
            (ErrorKind::BackendError, Set(C::Other)),
            (ErrorKind::DeviceBusy, Set(C::Other)),
            (ErrorKind::PermissionDenied, Set(C::Other)),
            (ErrorKind::InvalidInput, Set(C::Other)),
            (ErrorKind::UnsupportedConfig, Set(C::Other)),
            (ErrorKind::UnsupportedOperation, Set(C::Other)),
        ];
        for (kind, action) in table {
            assert_eq!(classify_error(kind), action, "{kind:?}");
        }
    }

    #[test]
    fn only_the_allowlisted_codes_are_fatal() {
        let fatal: Vec<ErrorKind> = [
            ErrorKind::DeviceNotAvailable,
            ErrorKind::StreamInvalidated,
            ErrorKind::HostUnavailable,
            ErrorKind::BackendError,
            ErrorKind::DeviceBusy,
            ErrorKind::ResourceExhausted,
        ]
        .into_iter()
        .filter(|k| matches!(classify_error(*k), ErrorAction::Set(c) if c.is_fatal()))
        .collect();
        assert_eq!(
            fatal,
            [
                ErrorKind::DeviceNotAvailable,
                ErrorKind::StreamInvalidated,
                ErrorKind::HostUnavailable
            ]
        );
    }

    #[test]
    fn latency_is_playback_minus_callback_in_frames() {
        let at = |callback, playback| OutputStreamTimestamp {
            callback: cpal::StreamInstant::from_nanos(callback),
            playback: cpal::StreamInstant::from_nanos(playback),
        };
        let table = [
            (at(1_000, 1_000 + 10_000_000), 48_000, 480),
            (at(1_000, 1_000 + 5_333_333), 48_000, 256),
            (at(0, 1_000_000_000), 44_100, 44_100),
            (at(5_000, 5_000), 48_000, 0),
            // Playback before the callback: unknown, not a huge number.
            (at(9_000_000, 0), 48_000, 0),
            (at(0, u64::MAX), 192_000, u32::MAX),
        ];
        for (timestamp, rate, frames) in table {
            assert_eq!(latency_frames(timestamp, rate), frames, "{timestamp:?}");
        }
    }

    #[test]
    fn buffer_plan_table() {
        use BufferSize::{Default as Auto, Fixed};
        let table = [
            (None, 256, vec![Fixed(256), Auto]),
            (Some((16, 8192)), 256, vec![Fixed(256), Auto]),
            (Some((512, 8192)), 256, vec![Auto]),
            (Some((16, 128)), 256, vec![Auto]),
            (Some((256, 512)), 256, vec![Fixed(256), Auto]),
            (Some((128, 256)), 256, vec![Fixed(256), Auto]),
            (Some((257, 512)), 256, vec![Auto]),
            // cpal rejects a 0-frame request, so it is never tried.
            (None, 0, vec![Auto]),
            (Some((0, 8192)), 0, vec![Auto]),
        ];
        for (range, requested, expected) in table {
            assert_eq!(buffer_plan(range, requested), expected, "{range:?}");
        }
    }

    #[test]
    fn stream_info_display_mentions_unsupported_buffer() {
        let mut info = StreamInfo {
            host: "h".into(),
            device: "d".into(),
            sample_rate: 48_000,
            channels: 2,
            sample_format: "f32".into(),
            buffer_frames: None,
            requested_buffer_frames: Some(128),
        };
        assert!(
            info.to_string()
                .ends_with("buffer default (requested 128 unsupported)")
        );
        info.buffer_frames = Some(128);
        assert!(info.to_string().ends_with("buffer 128"));
        info.buffer_frames = None;
        info.requested_buffer_frames = None;
        assert!(info.to_string().ends_with("buffer default"));
    }
}
