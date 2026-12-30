//! MIDI input for the app: `audio-io`'s devices feeding app-core's router.
//!
//! In debug builds `SYNTH_SMOKE_MIDI` names a FIFO whose bytes stand in for a
//! device (scripts/smoke-tui.py).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::{MidiInputs, MidiRouter, MidiStatus};
use engine::live::LiveProducer;

/// Shared between the device threads and the UI; the audio thread never sees
/// it.
type Router = Arc<Mutex<MidiRouter>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
enum Source {
    /// Not asked for yet.
    #[default]
    Closed,
    Devices(audio_io::midi::Manager),
    #[cfg(debug_assertions)]
    Fifo(Arc<Mutex<MidiStatus>>),
}

/// The frontend's [`MidiInputs`]. Nothing is opened until it is enabled.
#[derive(Debug, Default)]
pub struct MidiDevices {
    router: Router,
    source: Source,
    enabled: bool,
}

impl MidiDevices {
    fn open(&self) -> Source {
        let router = Arc::clone(&self.router);
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os("SYNTH_SMOKE_MIDI") {
            return Source::Fifo(fifo::start(path.into(), router));
        }
        Source::Devices(audio_io::midi::Manager::start(Arc::new(
            move |message: &[u8]| lock(&router).feed(message),
        )))
    }
}

impl MidiInputs for MidiDevices {
    fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if on && matches!(self.source, Source::Closed) {
            self.source = self.open();
        }
    }

    fn attach(&mut self, live: LiveProducer) {
        lock(&self.router).attach(live);
    }

    /// Without a target while disabled, so the devices stay silent.
    fn set_target(&mut self, track: Option<u8>) {
        lock(&self.router).set_target(track.filter(|_| self.enabled));
    }

    fn release_all(&mut self) {
        lock(&self.router).release_all();
    }

    fn status(&self) -> MidiStatus {
        match &self.source {
            Source::Closed => MidiStatus::default(),
            Source::Devices(manager) => {
                let status = manager.status();
                MidiStatus {
                    devices: status.devices,
                    error: status.error,
                }
            }
            #[cfg(debug_assertions)]
            Source::Fifo(status) => lock(status).clone(),
        }
    }
}

#[cfg(debug_assertions)]
mod fifo {
    //! A named pipe as a MIDI device: connected while a writer holds it open.

    use std::io::{BufReader, Read};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use app_core::MidiStatus;

    use super::{Router, lock};

    const NAME: &str = "smoke fifo";

    /// Cuts a byte stream into messages with a status byte, as a device
    /// delivers them.
    #[derive(Debug, Default)]
    pub(super) struct Splitter(Vec<u8>);

    impl Splitter {
        /// Takes one byte; returns a message once it is complete.
        pub(super) fn push(&mut self, byte: u8) -> Option<Vec<u8>> {
            if byte >= 0x80 {
                self.0.clear();
            } else if self.0.is_empty() {
                return None;
            }
            self.0.push(byte);
            let len = match self.0[0] & 0xF0 {
                0xC0 | 0xD0 => 2,
                0xF0 => 1,
                _ => 3,
            };
            (self.0.len() == len).then(|| std::mem::take(&mut self.0))
        }
    }

    pub(super) fn start(path: PathBuf, router: Router) -> Arc<Mutex<MidiStatus>> {
        let status = Arc::new(Mutex::new(MidiStatus::default()));
        let shared = Arc::clone(&status);
        std::thread::spawn(
            move || {
                while read_one_writer(&path, &router, &shared).is_ok() {}
            },
        );
        status
    }

    /// Waits for a writer and feeds the router until it closes the pipe.
    fn read_one_writer(
        path: &Path,
        router: &Router,
        status: &Mutex<MidiStatus>,
    ) -> std::io::Result<()> {
        let pipe = std::fs::File::open(path)?;
        lock(status).devices = vec![NAME.to_owned()];
        let mut splitter = Splitter::default();
        for byte in BufReader::new(pipe).bytes() {
            if let Some(message) = splitter.push(byte?) {
                lock(router).feed(&message);
            }
        }
        lock(status).devices.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(debug_assertions)]
    #[test]
    fn a_byte_stream_is_cut_into_messages() {
        let mut splitter = fifo::Splitter::default();
        let bytes = [7, 0x90, 60, 90, 0x80, 60, 0, 0x90, 61, 0xF8, 0xC1, 5, 9];
        let messages: Vec<Vec<u8>> = bytes.iter().filter_map(|b| splitter.push(*b)).collect();
        assert_eq!(
            messages,
            [
                vec![0x90, 60, 90],
                vec![0x80, 60, 0],
                vec![0xF8],
                vec![0xC1, 5]
            ]
        );
    }

    #[test]
    fn nothing_is_opened_before_it_is_enabled() {
        let mut midi = MidiDevices::default();
        midi.set_enabled(false);
        midi.set_target(Some(0));
        midi.release_all();
        assert!(matches!(midi.source, Source::Closed));
        assert_eq!(midi.status(), MidiStatus::default());
    }
}
