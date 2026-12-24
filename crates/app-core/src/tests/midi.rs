//! MIDI input: the router attached to real engines through the app.

use engine::StreamErrorCode;
use engine::live::LiveProducer;
use project::ids::TrackId;

use super::fake_backend::Rig;
use super::{press, status, type_command};
use crate::{App, MidiInputs, MidiRouter, MidiStatus, default_song};

/// A router without devices; the test sets what they would report.
#[derive(Default)]
pub(super) struct Inputs {
    pub(super) router: MidiRouter,
    status: MidiStatus,
    enabled: bool,
    attached: u32,
    target: Option<u8>,
    releases: u32,
}

impl MidiInputs for Inputs {
    fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    fn attach(&mut self, live: LiveProducer) {
        self.attached += 1;
        self.router.attach(live);
    }

    fn set_target(&mut self, track: Option<u8>) {
        self.target = track;
        self.router.set_target(track);
    }

    fn release_all(&mut self) {
        self.releases += 1;
        self.router.release_all();
    }

    fn status(&self) -> MidiStatus {
        self.status.clone()
    }
}

fn step(rig: &mut Rig, inputs: &mut Inputs, ms: u64) {
    for _ in 0..ms {
        rig.step();
        rig.app.supervise_midi(inputs);
    }
}

fn rig() -> (Rig, Inputs) {
    let mut rig = Rig::start(default_song(), []);
    let mut inputs = Inputs::default();
    step(&mut rig, &mut inputs, 5);
    (rig, inputs)
}

/// Whether the engine puts out sound, after time for a release to die away.
fn sounds(rig: &mut Rig, inputs: &mut Inputs) -> bool {
    step(rig, inputs, 3000);
    let engine = rig.fake.engine.as_mut().unwrap();
    super::render(engine, 4800).iter().any(|s| s.abs() > 1e-3)
}

fn devices(names: &[&str]) -> MidiStatus {
    MidiStatus {
        devices: names.iter().map(|n| (*n).to_owned()).collect(),
        error: None,
    }
}

#[test]
fn a_keyboard_plays_the_edited_track_until_the_key_is_up() {
    let (mut rig, mut inputs) = rig();
    assert_eq!(inputs.attached, 1);
    assert_eq!(inputs.target, Some(0));
    inputs.router.feed(&[0x90, 60, 100]);
    assert!(sounds(&mut rig, &mut inputs));
    inputs.router.feed(&[0x80, 60, 0]);
    assert!(!sounds(&mut rig, &mut inputs));
    assert_eq!(inputs.attached, 1, "handed over once");
}

#[test]
fn the_target_follows_the_edited_track() {
    let (mut rig, mut inputs) = rig();
    type_command(&mut rig.app, "track");
    step(&mut rig, &mut inputs, 5);
    let slot = rig.app.edited_track().unwrap().slot.0;
    assert_ne!(rig.app.edited_track().unwrap().id, TrackId(0));
    assert_ne!(slot, 0);
    assert_eq!(inputs.target, Some(slot));
}

#[test]
fn a_rebuilt_engine_gets_a_new_queue_and_forgets_the_held_keys() {
    let (mut rig, mut inputs) = rig();
    inputs.router.feed(&[0x90, 60, 100]);
    step(&mut rig, &mut inputs, 5);
    rig.shared()
        .set_stream_error(StreamErrorCode::DeviceNotAvailable);
    step(&mut rig, &mut inputs, 1000);
    assert!(rig.is_running());
    assert_eq!(inputs.attached, 2);
    inputs.router.feed(&[0x80, 60, 0]);
    assert!(!sounds(&mut rig, &mut inputs));
    inputs.router.feed(&[0x90, 62, 100]);
    assert!(sounds(&mut rig, &mut inputs));
}

#[test]
fn an_unplugged_keyboard_releases_its_keys() {
    let (mut rig, mut inputs) = rig();
    inputs.status = devices(&["Keys"]);
    step(&mut rig, &mut inputs, 1);
    assert_eq!(status(&rig.app), "MIDI: Keys connected");
    assert!(rig.app.view().midi);
    inputs.router.feed(&[0x90, 60, 100]);
    assert!(sounds(&mut rig, &mut inputs));
    assert_eq!(inputs.releases, 0);
    inputs.status = devices(&[]);
    step(&mut rig, &mut inputs, 1);
    assert_eq!(status(&rig.app), "MIDI: Keys disconnected");
    assert!(!rig.app.view().midi);
    assert_eq!(inputs.releases, 1);
    assert!(!sounds(&mut rig, &mut inputs));
}

#[test]
fn equal_names_are_counted() {
    let mut app = App::new();
    let mut inputs = Inputs {
        status: devices(&["Keys", "Keys"]),
        ..Inputs::default()
    };
    app.supervise_midi(&mut inputs);
    assert_eq!(status(&app), "MIDI: Keys connected, Keys connected");
    inputs.status = devices(&["Keys"]);
    app.supervise_midi(&mut inputs);
    assert_eq!(status(&app), "MIDI: Keys disconnected");
    assert_eq!(inputs.releases, 1);
}

#[test]
fn midi_off_releases_and_stays_silent_until_on() {
    let (mut rig, mut inputs) = rig();
    inputs.status = devices(&["Keys"]);
    inputs.router.feed(&[0x90, 60, 100]);
    step(&mut rig, &mut inputs, 1);
    type_command(&mut rig.app, "midi off");
    step(&mut rig, &mut inputs, 2);
    assert!(!inputs.enabled);
    assert_eq!(inputs.target, None);
    assert_eq!(inputs.releases, 1);
    assert!(!rig.app.view().midi);
    inputs.router.feed(&[0x90, 62, 100]);
    assert!(!sounds(&mut rig, &mut inputs));
    type_command(&mut rig.app, "midi");
    assert_eq!(status(&rig.app), "MIDI is off (:midi on)");
    type_command(&mut rig.app, "midi on");
    step(&mut rig, &mut inputs, 1);
    assert_eq!(inputs.target, Some(0));
    assert!(rig.app.view().midi);
}

#[test]
fn midi_lists_devices_and_says_why_there_are_none() {
    let mut app = App::new();
    let mut inputs = Inputs {
        status: MidiStatus {
            devices: Vec::new(),
            error: Some("no sequencer".to_owned()),
        },
        ..Inputs::default()
    };
    app.supervise_midi(&mut inputs);
    assert_eq!(status(&app), "", "a failure is only told when asked");
    type_command(&mut app, "midi");
    assert_eq!(status(&app), "MIDI unavailable: no sequencer");
    assert!(!app.status_is_error());
    inputs.status = devices(&["A", "B"]);
    app.supervise_midi(&mut inputs);
    press(&mut app, "esc");
    type_command(&mut app, "midi");
    assert_eq!(status(&app), "MIDI: A, B");
    inputs.status = devices(&[]);
    app.supervise_midi(&mut inputs);
    type_command(&mut app, "midi");
    assert_eq!(status(&app), "MIDI: no devices");
}

#[test]
fn no_midi_opens_nothing() {
    let mut app = App::new();
    app.init_midi(false);
    let mut inputs = Inputs::default();
    app.supervise_midi(&mut inputs);
    assert!(!inputs.enabled);
    assert_eq!(inputs.releases, 0);
}
