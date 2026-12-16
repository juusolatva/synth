//! Audio device I/O: host and device selection, stream setup, and the cpal
//! callback that drives the engine. This is the only crate that depends on
//! cpal (PLAN.md 2.6).
//!
//! Host choice on Linux: cpal's default host prefers native PipeWire (built
//! with the `pipewire` feature) and falls back to ALSA. `--host alsa` or
//! `--host pipewire` overrides it.

use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind, FromSample, Host, HostId, I24, SampleFormat, SizedSample,
    StreamConfig, SupportedBufferSize, SupportedStreamConfig,
};
use engine::{Engine, EngineConfig, EngineHandle, EngineShared, StreamErrorCode};

/// Requested device buffer when the device allows it (PLAN.md 11.11).
pub const DEFAULT_BUFFER_FRAMES: u32 = 256;

/// Largest chunk handed to the engine at once. Longer device buffers are
/// processed in several chunks, so the scratch buffer is allocated only once.
const MAX_CHUNK_FRAMES: usize = 4096;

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

/// Names of the hosts compiled in and usable on this machine.
#[must_use]
pub fn available_hosts() -> Vec<String> {
    cpal::available_hosts()
        .iter()
        .map(|id| id.name().to_owned())
        .collect()
}

fn select_host(name: Option<&str>) -> Result<Host, AudioError> {
    match name {
        None => Ok(cpal::default_host()),
        Some(name) => {
            let id: HostId = name.parse().map_err(|_| {
                AudioError::new(
                    "select host",
                    format!(
                        "unknown host {name:?} (available: {})",
                        available_hosts().join(", ")
                    ),
                )
            })?;
            cpal::host_from_id(id).map_err(|e| AudioError::from_cpal("open host", &e))
        }
    }
}

fn select_device(host: &Host, id: Option<&str>) -> Result<Device, AudioError> {
    match id {
        None => host
            .default_output_device()
            .ok_or_else(|| AudioError::new("open device", "no default output device")),
        Some(id) => {
            let parsed = id
                .parse()
                .map_err(|e| AudioError::from_cpal("parse device id", &e))?;
            host.device_by_id(&parsed)
                .ok_or_else(|| AudioError::new("open device", format!("no device with id {id}")))
        }
    }
}

fn device_label(device: &Device) -> String {
    match (device.id(), device.description()) {
        (Ok(id), Ok(desc)) => format!("{desc} ({id})"),
        (Ok(id), Err(_)) => id.to_string(),
        (Err(_), Ok(desc)) => desc.to_string(),
        (Err(_), Err(_)) => "unknown device".to_owned(),
    }
}

/// One output device as listed by [`enumerate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub host: String,
    /// Pass this to `--device`.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub sample_rate: Option<u32>,
    /// Supported fixed buffer sizes in frames, when the device reports them.
    pub buffer_range: Option<(u32, u32)>,
}

fn buffer_range(config: &SupportedStreamConfig) -> Option<(u32, u32)> {
    match config.buffer_size() {
        SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        SupportedBufferSize::Unknown => None,
    }
}

fn device_entry(
    host_name: &str,
    device: &Device,
    default_id: Option<&cpal::DeviceId>,
) -> DeviceEntry {
    let id = device.id().ok();
    let config = device.default_output_config().ok();
    DeviceEntry {
        host: host_name.to_owned(),
        id: id
            .as_ref()
            .map_or_else(|| "?".to_owned(), ToString::to_string),
        name: device
            .description()
            .map_or_else(|_| String::new(), |d| d.to_string()),
        is_default: id.is_some() && id.as_ref() == default_id,
        sample_rate: config.as_ref().map(SupportedStreamConfig::sample_rate),
        buffer_range: config.as_ref().and_then(buffer_range),
    }
}

fn host_entries(host_id: HostId, host: &Host) -> Result<Vec<DeviceEntry>, AudioError> {
    let default_id = host.default_output_device().and_then(|d| d.id().ok());
    let devices = host
        .output_devices()
        .map_err(|e| AudioError::from_cpal("list devices", &e))?;
    Ok(devices
        .map(|d| device_entry(host_id.name(), &d, default_id.as_ref()))
        .collect())
}

/// Lists the output devices of one host, or of every usable host when `host`
/// is `None` (hosts that fail to open or list are skipped then).
pub fn enumerate(host: Option<&str>) -> Result<Vec<DeviceEntry>, AudioError> {
    if let Some(name) = host {
        let chosen = select_host(Some(name))?;
        return host_entries(chosen.id(), &chosen);
    }
    let mut entries = Vec::new();
    for host_id in cpal::available_hosts() {
        let Ok(opened) = cpal::host_from_id(host_id) else {
            continue;
        };
        entries.extend(host_entries(host_id, &opened).unwrap_or_default());
    }
    Ok(entries)
}

/// Lists hosts and their output devices as `host: id — description` lines.
pub fn list_devices() -> Vec<String> {
    let entries = enumerate(None).unwrap_or_default();
    entries
        .iter()
        .map(|e| {
            let mark = if e.is_default { " (default)" } else { "" };
            format!("{}: {} — {}{mark}", e.host, e.id, e.name)
        })
        .collect()
}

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
pub(crate) fn buffer_plan(range: Option<(u32, u32)>, requested: u32) -> Vec<BufferSize> {
    match range {
        Some((min, max)) if !(min..=max).contains(&requested) => vec![BufferSize::Default],
        _ => vec![BufferSize::Fixed(requested), BufferSize::Default],
    }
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
    let host = select_host(opts.host.as_deref())?;
    let device = select_device(&host, opts.device.as_deref())?;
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

    let data_fn = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        let start = Instant::now();
        let frames = data.len() / channels;
        for chunk in data.chunks_mut(MAX_CHUNK_FRAMES * channels) {
            let n = chunk.len() / channels;
            let stereo = &mut scratch[..n * 2];
            engine.process(stereo);
            write_frames(chunk, stereo, channels);
        }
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

/// Writes interleaved stereo `src` into a device buffer with `channels`
/// channels: mono gets the average, stereo is copied, extra channels are silent.
fn write_frames<T: SizedSample + FromSample<f32>>(dst: &mut [T], src: &[f32], channels: usize) {
    let silence = T::from_sample(0.0f32);
    for (out, lr) in dst.chunks_exact_mut(channels).zip(src.as_chunks::<2>().0) {
        match out {
            [mono] => *mono = T::from_sample(0.5 * (lr[0] + lr[1])),
            [l, r, rest @ ..] => {
                *l = T::from_sample(lr[0]);
                *r = T::from_sample(lr[1]);
                rest.fill(silence);
            }
            [] => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_mapping() {
        let src = [0.5f32, -0.25, 1.0, 0.0];
        let mut mono = [0.0f32; 2];
        write_frames(&mut mono, &src, 1);
        assert_eq!(mono, [0.125, 0.5]);

        let mut stereo = [0.0f32; 4];
        write_frames(&mut stereo, &src, 2);
        assert_eq!(stereo, src);

        let mut quad = [9.0f32; 8];
        write_frames(&mut quad, &src, 4);
        assert_eq!(quad, [0.5, -0.25, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn integer_formats_convert_full_scale() {
        let src = [1.0f32, -1.0];
        let mut out = [0i16; 2];
        write_frames(&mut out, &src, 2);
        assert_eq!(out[0], i16::MAX);
        assert_eq!(out[1], i16::MIN);
    }

    #[test]
    fn unknown_host_is_an_error() {
        let Err(err) = select_host(Some("no-such-host")) else {
            panic!("expected an error")
        };
        assert_eq!(err.context, "select host");
    }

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
        ];
        for (range, requested, expected) in table {
            assert_eq!(buffer_plan(range, requested), expected, "{range:?}");
        }
    }

    #[test]
    fn enumerate_without_devices_is_ok_and_empty() {
        // On a machine with devices the list is non-empty; either way it is Ok.
        let entries = enumerate(None).expect("enumerating all hosts never fails");
        assert!(entries.iter().all(|e| !e.host.is_empty()));
    }

    #[test]
    fn select_unknown_device_names_the_id() {
        let Some(host) = cpal::available_hosts()
            .into_iter()
            .find_map(|id| cpal::host_from_id(id).ok())
        else {
            return; // no usable host on this machine
        };
        let id = format!("{}:no-such-device", host.id().name());
        let Err(err) = select_device(&host, Some(&id)) else {
            panic!("expected an error")
        };
        assert!(err.message.contains(&format!("no device with id {id}")));
    }

    #[test]
    fn host_unavailable_is_an_error_not_a_panic() {
        // CI has no PipeWire daemon; a developer machine may, so accept Ok.
        let _ = enumerate(Some("pipewire"));
    }

    #[test]
    fn unknown_host_lists_available_hosts() {
        let Err(err) = select_host(Some("no-such-host")) else {
            panic!("expected an error")
        };
        let all = available_hosts();
        assert!(all.iter().all(|h| err.message.contains(h.as_str())));
        assert!(err.message.contains("no-such-host"));
    }

    #[test]
    fn enumerate_unknown_host_is_error() {
        let err = enumerate(Some("no-such-host")).unwrap_err();
        assert_eq!(err.context, "select host");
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
