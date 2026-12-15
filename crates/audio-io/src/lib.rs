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
    StreamConfig, SupportedBufferSize,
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
}

impl std::fmt::Display for StreamInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let buffer = self
            .buffer_frames
            .map_or_else(|| "default".to_owned(), |n| n.to_string());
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
}

impl AudioError {
    fn new(context: &'static str, err: impl std::fmt::Display) -> Self {
        Self {
            context,
            message: err.to_string(),
        }
    }
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.context, self.message)
    }
}

impl std::error::Error for AudioError {}

fn select_host(name: Option<&str>) -> Result<Host, AudioError> {
    match name {
        None => Ok(cpal::default_host()),
        Some(name) => {
            let id: HostId = name
                .parse()
                .map_err(|e| AudioError::new("select host", e))?;
            cpal::host_from_id(id).map_err(|e| AudioError::new("open host", e))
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
                .map_err(|e| AudioError::new("parse device id", e))?;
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

/// Lists hosts and their output devices as `host: id — description` lines.
pub fn list_devices() -> Vec<String> {
    let mut lines = Vec::new();
    for host_id in cpal::available_hosts() {
        let Ok(host) = cpal::host_from_id(host_id) else {
            continue;
        };
        let default_id = host.default_output_device().and_then(|d| d.id().ok());
        match host.output_devices() {
            Ok(devices) => {
                for d in devices {
                    let id = d.id().map_or_else(|_| "?".to_owned(), |id| id.to_string());
                    let desc = d
                        .description()
                        .map_or_else(|_| String::new(), |d| d.to_string());
                    let mark = if d.id().ok() == default_id {
                        " (default)"
                    } else {
                        ""
                    };
                    lines.push(format!("{}: {id} — {desc}{mark}", host_id.name()));
                }
            }
            Err(e) => lines.push(format!("{}: error listing devices: {e}", host_id.name())),
        }
    }
    lines
}

/// Opens the output device, builds an [`Engine`] at the device's sample rate,
/// moves it into the audio callback and starts the stream.
pub fn open(opts: &OutputOptions) -> Result<(AudioOutput, EngineHandle), AudioError> {
    let host = select_host(opts.host.as_deref())?;
    let device = select_device(&host, opts.device.as_deref())?;
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::new("query device config", e))?;

    let wanted = opts.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES);
    let buffer_frames = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&wanted) => Some(wanted),
        _ => None,
    };
    let config = StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: buffer_frames.map_or(BufferSize::Default, BufferSize::Fixed),
    };
    if config.channels == 0 {
        return Err(AudioError::new(
            "open device",
            "device reports zero output channels",
        ));
    }

    let (engine, handle) = Engine::new(EngineConfig {
        sample_rate: config.sample_rate,
    });
    let shared = std::sync::Arc::clone(&handle.shared);
    let format = supported.sample_format();
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, engine, shared),
        SampleFormat::F64 => build::<f64>(&device, config, engine, shared),
        SampleFormat::I32 => build::<i32>(&device, config, engine, shared),
        SampleFormat::I24 => build::<I24>(&device, config, engine, shared),
        SampleFormat::I16 => build::<i16>(&device, config, engine, shared),
        SampleFormat::I8 => build::<i8>(&device, config, engine, shared),
        SampleFormat::U32 => build::<u32>(&device, config, engine, shared),
        SampleFormat::U16 => build::<u16>(&device, config, engine, shared),
        SampleFormat::U8 => build::<u8>(&device, config, engine, shared),
        other => {
            return Err(AudioError::new(
                "open device",
                format!("unsupported sample format {other}"),
            ));
        }
    }?;
    stream
        .play()
        .map_err(|e| AudioError::new("start stream", e))?;

    let info = StreamInfo {
        host: host.id().name().to_owned(),
        device: device_label(&device),
        sample_rate: config.sample_rate,
        channels: config.channels,
        sample_format: format.to_string(),
        buffer_frames,
    };
    Ok((AudioOutput { stream, info }, handle))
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
    let err_fn = move |err: cpal::Error| {
        let code = match err.kind() {
            ErrorKind::Xrun => {
                err_shared.note_xrun();
                return;
            }
            ErrorKind::DeviceChanged => StreamErrorCode::DeviceChanged,
            ErrorKind::DeviceNotAvailable => StreamErrorCode::DeviceNotAvailable,
            ErrorKind::StreamInvalidated => StreamErrorCode::StreamInvalidated,
            ErrorKind::RealtimeDenied => StreamErrorCode::RealtimeDenied,
            _ => StreamErrorCode::Other,
        };
        err_shared.set_stream_error(code);
    };
    device
        .build_output_stream(config, data_fn, err_fn, None)
        .map_err(|e| AudioError::new("build stream", e))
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
}
