//! The single meter reader against a real engine (M12 2.6): one `take` per
//! live slot per tick, the transport meter unchanged, resets on rebuild.

use project::routing::MASTER_INDEX;

use super::fake_backend::Rig;
use super::{press, render, running};
use crate::meter_ballistics::MeterBallistics;
use crate::view::AudioView;
use crate::{App, default_song};

/// The displayed `(peak_db, peak_hold_db)` of the transport bar.
fn transport(app: &App) -> (f32, f32) {
    match app.view().audio {
        AudioView::Running {
            peak_db,
            peak_hold_db,
            ..
        } => (peak_db, peak_hold_db),
        other => panic!("{other:?}"),
    }
}

/// The transport meter as it was before the single reader: one master peak
/// per tick, one fall, one hold.
struct OldTransportMeter {
    peak_db: f32,
    hold: MeterBallistics,
}

impl OldTransportMeter {
    fn new() -> Self {
        Self {
            peak_db: crate::app::METER_FLOOR_DB,
            hold: MeterBallistics::default(),
        }
    }

    fn tick(&mut self, linear_peak: f32, dt_s: f32) {
        let new_peak = dsp::db::gain_to_db(linear_peak).max(crate::app::METER_FLOOR_DB);
        let fallen = (self.peak_db - 20.0 * dt_s).max(crate::app::METER_FLOOR_DB);
        self.peak_db = new_peak.max(fallen);
        self.hold.step(self.peak_db, dt_s * 1000.0);
    }
}

#[test]
fn transport_meter_unchanged_bit_identical() {
    // Two identical engines: the app reads one through `MeterState`, the
    // reference reads the other the old way.
    let (mut app, mut engine) = running(default_song());
    let (mut ref_app, mut ref_engine) = running(default_song());
    press(&mut app, "enter");
    press(&mut ref_app, "enter");
    let mut old = OldTransportMeter::new();
    let mut now = 0u64;
    let mut moved = 0;
    for step in 0..120 {
        render(&mut engine, 768);
        render(&mut ref_engine, 768);
        let dt_ms = if step % 7 == 0 { 40 } else { 16 };
        now += dt_ms;
        app.tick(now);
        // What `tick` does besides the meters, so both engines hear the same.
        ref_app.end_auditions_where(|a| a.off_at_ms <= now);
        ref_app.flush();
        let ref_peak = {
            let crate::app::AudioState::Running(a) = &ref_app.audio else {
                panic!("running")
            };
            a.handle.shared.take_master_peak()
        };
        old.tick(ref_peak, dt_ms as f32 / 1000.0);
        let (peak, hold) = transport(&app);
        assert_eq!(peak.to_bits(), old.peak_db.to_bits(), "peak at step {step}");
        assert_eq!(
            hold.to_bits(),
            old.hold.peak_hold_db.to_bits(),
            "hold at step {step}"
        );
        moved += usize::from(peak > crate::app::METER_FLOOR_DB);
    }
    assert!(moved > 3, "the note was audible: {moved}");
}

#[test]
fn master_channels_are_published_and_peak_is_the_louder() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 4800);
    app.tick(16);
    let AudioView::Running {
        peak_db,
        master_peak_l_db,
        master_peak_r_db,
        ..
    } = app.view().audio
    else {
        panic!("running")
    };
    assert!(peak_db > crate::app::METER_FLOOR_DB);
    assert_eq!(peak_db, master_peak_l_db.max(master_peak_r_db));
}

#[test]
fn each_slot_is_taken_once_per_tick() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 4800);
    app.tick(16);
    // The tick consumed the published peaks: a second reader sees nothing.
    let crate::app::AudioState::Running(a) = &app.audio else {
        panic!("running")
    };
    assert_eq!(a.handle.shared.meters.master().take().peak_l, 0.0);
    assert_eq!(a.handle.shared.meters.track(0).take().peak_l, 0.0);
    // And the tick took them: the state saw the note on the track strip.
    assert!(app.meters.slots[0].peak_db[0] > crate::app::METER_FLOOR_DB);
    assert!(app.meters.slots[MASTER_INDEX].peak_db[0] > crate::app::METER_FLOOR_DB);
}

#[test]
fn only_existing_strips_are_polled() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 4800);
    // The engine published peaks on track 0 and the master. The app forgets
    // the track without telling the engine, so slot 0 has no live strip.
    app.project.tracks.clear();
    app.tick(16);
    let crate::app::AudioState::Running(a) = &app.audio else {
        panic!("running")
    };
    let meters = &a.handle.shared.meters;
    // A slot without a strip keeps its published value: nobody took it.
    assert!(
        meters.track(0).take().peak_l > 0.0,
        "unused slot was polled"
    );
    // A used strip's slot was consumed by the tick.
    assert_eq!(meters.master().take().peak_l, 0.0);
    assert_eq!(
        app.meters.slots[0],
        crate::meter_state::StripMeter::default()
    );
    assert!(app.meters.slots[MASTER_INDEX].peak_db[0] > crate::app::METER_FLOOR_DB);
}

#[test]
fn meter_state_resets_on_rebuild() {
    let mut rig = Rig::start(default_song(), []);
    rig.press("enter");
    rig.run(100);
    rig.app.meters.slots[0].clip_latched = true;
    rig.app.meters.slots[MASTER_INDEX].clip_latched = true;
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(
        rig.app.meters.slots.iter().all(|m| !m.clip_latched),
        "the latch does not survive a new engine"
    );
    rig.run(20);
    // The new engine's counts start at 0: only the baseline, no latch.
    assert_eq!(rig.app.meters.master().last_clip, Some(0));
    assert!(!rig.app.meters.master().clip_latched);
}

#[test]
fn meter_state_resets_on_strip_removal() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 4800);
    app.tick(16);
    assert!(app.meters.slots[0].peak_db[0] > crate::app::METER_FLOOR_DB);
    app.meters.slots[0].clip_latched = true;
    app.project.tracks.clear();
    app.tick(32);
    assert_eq!(
        app.meters.slots[0],
        crate::meter_state::StripMeter::default()
    );
}

#[test]
fn loading_a_song_with_the_same_slots_clears_the_meters() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 4800);
    app.tick(16);
    app.meters.slots[0].clip_latched = true;
    app.meters.slots[MASTER_INDEX].clip_latched = true;
    assert!(app.meters.master().hold[0].peak_hold_db > crate::app::METER_FLOOR_DB);
    app.load_project(default_song(), None);
    assert_eq!(app.meters, crate::meter_state::MeterState::default());
}
