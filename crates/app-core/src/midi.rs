//! MIDI keyboards as the app sees them. A frontend implements [`MidiInputs`]
//! around a [`MidiRouter`](crate::MidiRouter) and calls
//! [`App::supervise_midi`] once per frame.

use engine::live::LiveProducer;

use crate::app::App;

/// The connected inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MidiStatus {
    /// Names of the connected devices.
    pub devices: Vec<String>,
    /// Why devices cannot be listed or opened.
    pub error: Option<String>,
}

/// The frontend's MIDI devices and their router.
pub trait MidiInputs {
    /// Turns device input on or off. Nothing is opened before the first "on".
    fn set_enabled(&mut self, on: bool);
    /// A new engine's live queue.
    fn attach(&mut self, live: LiveProducer);
    /// The track slot new notes play. Called every frame.
    fn set_target(&mut self, track: Option<u8>);
    /// Releases every held note.
    fn release_all(&mut self);
    fn status(&self) -> MidiStatus;
}

/// The app's side of MIDI input.
#[derive(Debug)]
pub(crate) struct MidiState {
    enabled: bool,
    /// The queue of an engine the inputs have not been given yet.
    live: Option<LiveProducer>,
    /// Whether the inputs were enabled at the last frame.
    running: bool,
    /// What the inputs reported last.
    seen: MidiStatus,
}

impl Default for MidiState {
    fn default() -> Self {
        Self {
            enabled: true,
            live: None,
            running: false,
            seen: MidiStatus::default(),
        }
    }
}

impl MidiState {
    pub(crate) fn new_engine(&mut self, live: Option<LiveProducer>) {
        self.live = live;
    }
}

/// The entries of `a` that `b` lacks, counting equal names one by one.
fn missing_from(a: &[String], b: &[String]) -> Vec<String> {
    let mut rest: Vec<&String> = b.iter().collect();
    let mut missing = Vec::new();
    for name in a {
        match rest.iter().position(|r| *r == name) {
            Some(i) => {
                rest.swap_remove(i);
            }
            None => missing.push(name.clone()),
        }
    }
    missing
}

impl App {
    /// The startup state: `enabled` unless the user passed `--no-midi`.
    pub fn init_midi(&mut self, enabled: bool) {
        self.midi.enabled = enabled;
    }

    /// Frontends call this once per frame, after `supervise_audio`: it hands
    /// the inputs a new engine's queue and the edited (or recorded) track, and reports
    /// devices that came or went.
    pub fn supervise_midi(&mut self, inputs: &mut dyn MidiInputs) {
        if let Some(live) = self.midi.live.take() {
            inputs.attach(live);
        }
        let enabled = self.midi.enabled;
        inputs.set_enabled(enabled);
        let track = self.play_track().map(|t| t.slot.0);
        inputs.set_target(track.filter(|_| enabled));
        if std::mem::replace(&mut self.midi.running, enabled) && !enabled {
            inputs.release_all();
        }
        if enabled {
            self.note_midi_devices(inputs);
        }
    }

    fn note_midi_devices(&mut self, inputs: &mut dyn MidiInputs) {
        let status = inputs.status();
        if status == self.midi.seen {
            return;
        }
        let gone = missing_from(&self.midi.seen.devices, &status.devices);
        let new = missing_from(&status.devices, &self.midi.seen.devices);
        self.midi.seen = status;
        // A device that is gone sends no more note-offs.
        if !gone.is_empty() {
            inputs.release_all();
        }
        let gone = gone.iter().map(|n| format!("{n} disconnected"));
        let new = new.iter().map(|n| format!("{n} connected"));
        let changes: Vec<String> = gone.chain(new).collect();
        if !changes.is_empty() {
            self.set_status(format!("MIDI: {}", changes.join(", ")));
        }
    }

    /// Whether a MIDI device is connected and in use.
    pub(crate) fn midi_connected(&self) -> bool {
        self.midi.enabled && !self.midi.seen.devices.is_empty()
    }

    /// `:midi [on|off]`: turns MIDI input on or off, or lists the devices.
    pub(crate) fn midi_command(&mut self, on: Option<bool>) {
        if let Some(on) = on {
            self.midi.enabled = on;
        }
        let seen = &self.midi.seen;
        let text = match (on, self.midi.enabled) {
            (_, false) => "MIDI is off (:midi on)".to_owned(),
            (Some(_), true) => "MIDI is on".to_owned(),
            (None, true) if !seen.devices.is_empty() => {
                format!("MIDI: {}", seen.devices.join(", "))
            }
            (None, true) => match &seen.error {
                Some(error) => format!("MIDI unavailable: {error}"),
                None => "MIDI: no devices".to_owned(),
            },
        };
        self.set_status(text);
    }
}
