//! The real audio device owner: `AudioBackend` on top of `audio-io`.

use app_core::{AudioBackend, Fallback, OpenedAudio};
use audio_io::{AudioError, AudioOutput, OutputOptions};
use engine::{Engine, EngineConfig};

/// Opens and closes the cpal stream on behalf of the app.
///
/// The stream is dropped only in [`AudioBackend::close`], on the UI thread:
/// dropping it joins the host's audio thread, so it must never happen inside
/// an error callback (PLAN.md 2.3).
pub struct CpalBackend {
    options: OutputOptions,
    output: Option<AudioOutput>,
}

impl CpalBackend {
    pub fn new(options: OutputOptions) -> Self {
        Self {
            options,
            output: None,
        }
    }
}

/// The options to try for a fallback step (B7): the requested output, the
/// same host's default device, or the system default.
pub fn options_for(requested: &OutputOptions, fallback: Fallback) -> OutputOptions {
    let mut opts = requested.clone();
    match fallback {
        Fallback::Requested => {}
        Fallback::DefaultDevice => opts.device = None,
        Fallback::SystemDefault => {
            opts.host = None;
            opts.device = None;
        }
    }
    opts
}

/// Points a failed `--device` lookup at `--list-devices`.
pub fn describe_error(err: &AudioError, options: &OutputOptions) -> String {
    let text = err.to_string();
    match &options.device {
        Some(_) if err.context.contains("device") => {
            format!("{text} (run `synth --list-devices` for the ids)")
        }
        _ => text,
    }
}

impl AudioBackend for CpalBackend {
    fn open(&mut self, fallback: Fallback) -> Result<OpenedAudio, String> {
        debug_assert!(self.output.is_none(), "open before close");
        let opts = options_for(&self.options, fallback);
        let (output, handle) = audio_io::open_engine(&opts, |sample_rate| {
            Engine::bare(EngineConfig { sample_rate })
        })
        .map_err(|e| describe_error(&e, &opts))?;
        let label = output.info().to_string();
        self.output = Some(output);
        Ok(OpenedAudio { handle, label })
    }

    fn close(&mut self) {
        self.output = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requested() -> OutputOptions {
        OutputOptions {
            host: Some("alsa".into()),
            device: Some("alsa:hw".into()),
            buffer_frames: Some(128),
        }
    }

    #[test]
    fn fallback_ladder_widens_the_options() {
        let r = requested();
        let ladder = [
            Fallback::Requested,
            Fallback::DefaultDevice,
            Fallback::SystemDefault,
        ]
        .map(|f| options_for(&r, f));
        assert_eq!(ladder[0], r);
        assert_eq!(
            (&ladder[1].host, &ladder[1].device, ladder[1].buffer_frames),
            (&r.host, &None, Some(128))
        );
        assert_eq!(
            (&ladder[2].host, &ladder[2].device, ladder[2].buffer_frames),
            (&None, &None, Some(128))
        );
    }

    #[test]
    fn device_errors_suggest_list_devices() {
        let err = AudioError {
            context: "open device",
            message: "no device with id alsa:nope".into(),
            kind: None,
        };
        let msg = describe_error(&err, &requested());
        assert!(
            msg.contains("alsa:nope") && msg.contains("--list-devices"),
            "{msg}"
        );
        let plain = describe_error(&err, &OutputOptions::default());
        assert!(!plain.contains("--list-devices"), "{plain}");
    }

    #[test]
    fn close_without_open_is_idempotent() {
        let mut b = CpalBackend::new(OutputOptions::default());
        b.close();
        b.close();
    }
}
