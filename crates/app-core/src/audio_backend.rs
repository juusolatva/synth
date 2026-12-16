//! The seam between the app and the audio device (PLAN.md 2.6).
//!
//! app-core never touches a sound API: the frontend implements
//! [`AudioBackend`] (the tui wraps `audio-io`), and tests use a scripted fake.

use engine::EngineHandle;

/// Which output to try, from most to least specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// What the user asked for (`--host`, `--device`, `--buffer`).
    Requested,
    /// The same host, its default output device.
    DefaultDevice,
    /// The default host and its default device.
    SystemDefault,
}

impl Fallback {
    /// Words for the status line, `None` for the requested output.
    pub(crate) fn describe(self) -> Option<&'static str> {
        match self {
            Self::Requested => None,
            Self::DefaultDevice => Some("default device"),
            Self::SystemDefault => Some("system default"),
        }
    }
}

/// A freshly opened stream: the engine handle (the engine itself runs in the
/// stream's callback) and a description of the device for the UI.
#[derive(Debug)]
pub struct OpenedAudio {
    pub handle: EngineHandle,
    pub label: String,
}

/// The frontend's audio device owner.
pub trait AudioBackend {
    /// Opens a stream at the device's rate with a fresh bare engine; the
    /// stream is playing. Any previous stream has already been closed.
    ///
    /// # Errors
    /// A message for the user when no stream could be started.
    fn open(&mut self, fallback: Fallback) -> Result<OpenedAudio, String>;

    /// Stops and drops the stream and the engine inside it. Idempotent. Called
    /// on the UI thread only, never from an error callback: dropping a stream
    /// joins the host's audio thread (PLAN.md 2.3).
    fn close(&mut self);
}
