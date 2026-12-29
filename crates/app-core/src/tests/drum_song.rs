//! The M13 Done-when (PLAN.md section 9): a drum loop made with key actions
//! only plays through the mixer of a real in-process engine, then survives a
//! swap to a synth, undo, save and reload.

use std::sync::{Arc, LazyLock};

use engine::crash::CrashBank;
use engine::synth::compile_patch;
use project::model::{EffectKind, InstrumentRef, LoopRegion, Project};

use super::kit_ops::choose;
use super::mixer_screen::press_keys;
use super::mixer_song::{Rig, SR, assert_mixers_equal, render_song, rms_db};
use super::{cleanup, press, render, running, temp_path, type_command};
use crate::default_song;

/// One 1/16 step at the default 120 bpm, in seconds.
const STEP_S: f64 = 0.125;

/// The pads of the factory kit used in the loop.
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;

/// `(step, pitch)` of every hit in the pattern named `name`, sorted.
fn hits(p: &Project, name: &str) -> Vec<(i64, u8)> {
    let pattern = p.patterns.iter().find(|x| x.name == name).expect(name);
    let mut all: Vec<(i64, u8)> = pattern
        .notes
        .iter()
        .map(|n| (n.start / 240, n.pitch))
        .collect();
    all.sort_unstable();
    all
}

/// `count` presses of `key`, as a `press_keys` script.
fn times(key: &str, count: usize) -> String {
    vec![key; count].join(" ")
}

/// The interleaved stereo samples of `from_s..to_s`.
fn window(samples: &[f32], from_s: f64, to_s: f64) -> &[f32] {
    let at = |s: f64| (s * f64::from(SR)) as usize * 2;
    &samples[at(from_s)..at(to_s)]
}

fn silent(samples: &[f32]) -> bool {
    samples.iter().all(|x| x.abs() < 1e-6)
}

/// An open hat on step 15 rings on into the next bar; a closed hat on step 16
/// cuts it. Leaves both hits in the pattern and the cursor on the closed one.
fn open_hat_is_choked_by_a_closed_hat(r: &mut Rig) {
    r.step(&format!("k k k {} enter", times("l", 14)), 1);
    let ringing = render_song(&r.app.project);
    r.step("j l enter", 1);
    let choked = render_song(&r.app.project);
    // Past the closed hat's own decay, before anything else sounds.
    let (from, to) = (15.0 * STEP_S + 0.14, 17.5 * STEP_S);
    let (long, short) = (
        rms_db(window(&ringing, from, to)),
        rms_db(window(&choked, from, to)),
    );
    assert!(long > -90.0, "the open hat still rings: {long} dB");
    assert!(
        short < long - 20.0,
        "the closed hat cuts it: {short} dB against {long} dB"
    );
}

/// Kick on beats 1 and 3, snare on 2 and 4, closed hats between.
fn add_the_loop(r: &mut Rig) {
    let eight = times("l", 8);
    let four = times("l", 4);
    r.step(&format!("j j H enter {eight} enter"), 2);
    r.step(&format!("H k {four} enter {eight} enter"), 2);
    r.step(&format!("H k l l enter {four} enter {four} enter"), 3);
}

/// Plays the song and returns whether the drum strip's meter moved.
fn drum_meter_moves(r: &mut Rig) -> bool {
    r.step("space", 0);
    let mut moved = false;
    for _ in 0..100 {
        r.tick();
        moved |= r.strip("Track 2").meter.fill_eighths.iter().any(|&f| f > 0);
    }
    r.step("space", 0);
    moved
}

/// Every pad of the engine plays the patch the project compiles to.
fn check_pads(r: &Rig) {
    let track = &r.app.project.tracks[1];
    let InstrumentRef::DrumKit(id) = track.instrument else {
        panic!("not a drum track: {:?}", track.instrument);
    };
    let kit = r.app.project.kit(id).expect("the kit");
    assert_eq!(kit.pads.len(), 6);
    for (i, pad) in kit.pads.iter().enumerate() {
        let patch = r.app.project.patch(pad.patch()).expect("the pad's patch");
        assert_eq!(
            r.engine.live_pad_patch(usize::from(track.slot.0), i as u8),
            Some(compile_patch(patch)),
            "pad {i}"
        );
    }
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|x| x.to_bits()).collect()
}

/// An EQ on the drum strip and a send to a new reverb return.
fn add_eq_and_reverb_send(r: &mut Rig) {
    r.step("R", 1);
    r.cursor_to(project::ids::StripId::Track(r.track("Track 2")));
    press_keys(&mut r.app, "J");
    r.step("a enter", 1);
    // A boost on the low shelf: a default EQ changes nothing.
    r.step("enter j j j l l l l l l", 1);
    press_keys(&mut r.app, "esc J");
    r.step("a enter", 1);
    r.step("L L L", 1);
    press_keys(&mut r.app, "K K");
    let strip = &r.app.project.tracks[1].strip;
    assert_eq!(strip.inserts[0].kind, EffectKind::Eq);
    assert!(strip.inserts[0].params["b1_gain_db"] > 0.0);
    assert_eq!(strip.sends.len(), 1);
    assert_eq!(
        r.app.project.mixer.returns[0].strip.inserts[0].kind,
        EffectKind::Reverb
    );
}

/// The render changes without the drum strip's EQ, and without its send.
fn eq_and_send_are_heard(p: &Project, playing: &[f32]) {
    let mut flat = p.clone();
    flat.tracks[1].strip.inserts.clear();
    assert_ne!(bits(&render_song(&flat)), bits(playing), "the EQ");
    let mut dry = p.clone();
    dry.tracks[1].strip.sends.clear();
    assert_ne!(bits(&render_song(&dry)), bits(playing), "the reverb send");
}

/// A knob of the snare, then the track turned into a synth and back by undo.
fn edit_a_pad_and_swap(r: &mut Rig) {
    r.step("3", 0);
    r.step("K", 0);
    assert_eq!(r.app.view().patch_name, "Snare");
    let before = r.app.project.clone();
    r.step("j l", 1);
    assert_ne!(r.app.project.patches, before.patches, "a knob turned");
    check_pads(r);
    let kit = r.app.project.clone();
    let steps = r.app.history.undo_len();
    choose(&mut r.app, "Synth track");
    r.finish("Synth track", steps, 1);
    assert!(!r.app.project.tracks[1].instrument.is_kit());
    press(&mut r.app, "u");
    r.check_mirror();
    assert_eq!(r.app.project, kit);
    check_pads(r);
}

fn save_and_reload(r: &mut Rig) {
    let path = temp_path("drum-song");
    type_command(&mut r.app, &format!("w {}", path.display()));
    assert!(!r.app.status_is_error());
    let fresh = Rig::load(&path);
    assert_eq!(fresh.app.project, r.app.project);
    check_pads(&fresh);
    assert_mixers_equal(&fresh.engine.mixer_state(), &r.engine.mixer_state());
    let (a, b) = (render_song(&r.app.project), render_song(&fresh.app.project));
    assert_eq!(bits(&a), bits(&b));
    cleanup(&path);
}

#[test]
fn a_drum_loop_plays_through_the_mixer_and_survives_swap_save_and_reload() {
    let mut r = Rig::new();
    r.command("track", 1);
    let steps = r.app.history.undo_len();
    choose(&mut r.app, "Drum Kit");
    r.finish("Drum Kit", steps, 1);
    r.step("2", 0);
    open_hat_is_choked_by_a_closed_hat(&mut r);
    add_the_loop(&mut r);
    let mut want = vec![(0, KICK), (8, KICK), (4, SNARE), (12, SNARE), (14, OPEN)];
    want.extend([2, 6, 10, 15].map(|step| (step, CLOSED)));
    want.sort_unstable();
    assert_eq!(hits(&r.app.project, "Drums 1"), want);
    assert_eq!(hits(&r.app.project, "Pattern 1"), []);

    r.step("4", 0);
    add_eq_and_reverb_send(&mut r);
    assert!(drum_meter_moves(&mut r), "the drum strip's meter");
    let playing = render_song(&r.app.project);
    assert!(playing.iter().all(|x| x.is_finite()));
    assert!(!silent(&playing));
    eq_and_send_are_heard(&r.app.project, &playing);
    r.step("m", 1);
    assert!(silent(&render_song(&r.app.project)), "muted");
    r.step("m", 1);

    edit_a_pad_and_swap(&mut r);
    save_and_reload(&mut r);
}

/// The keys of the README's "Make a drum loop", pressed after `:track`.
pub(super) fn readme_loop_keys() -> [String; 4] {
    [
        format!("p {} enter", times("j", 40)),
        format!("enter {} enter", times("l", 8)),
        format!("k H {} enter {} enter", times("l", 4), times("l", 8)),
        format!("k H {}", ["enter l l"; 8].join(" ")),
    ]
}

/// The "make a drum loop" keys of the README, from a new song.
#[test]
fn the_readme_drum_loop_keys_make_a_loop() {
    let mut r = Rig::new();
    type_command(&mut r.app, "track");
    for script in &readme_loop_keys() {
        press_keys(&mut r.app, script);
    }
    assert!(!r.app.status_is_error());
    let mut want = vec![(0, KICK), (8, KICK), (4, SNARE), (12, SNARE)];
    want.extend((0..8).map(|beat| (beat * 2, CLOSED)));
    want.sort_unstable();
    assert_eq!(hits(&r.app.project, "Drums 1"), want);
    assert_eq!(
        r.app.project.patterns[0].notes,
        default_song().patterns[0].notes
    );
}

/// Seconds 0 to 4 of playing one bar with a crash on step 16, looped or not.
fn play_last_step_crash(looped: bool) -> Vec<f32> {
    // Live playing does not wait for the buffers, so they are made first.
    static CRASH: LazyLock<Arc<CrashBank>> =
        LazyLock::new(|| engine::crash::prepare_blocking(48_000));
    LazyLock::force(&CRASH);
    let mut r = Rig::new();
    r.command("track", 1);
    choose(&mut r.app, "Drum Kit");
    // The crash is the pad below the ride, the top row.
    press_keys(&mut r.app, &format!("2 K j {} enter", times("l", 15)));
    let mut project = r.app.project;
    let bar = 16 * 240;
    project.loop_region = looped.then_some(LoopRegion { start: 0, end: bar });
    project.tracks[1].clips[0].length = bar;
    let (mut app, mut engine) = running(project);
    app.tick(10);
    // Past the fade-in of the mixer, so both runs start settled.
    render(&mut engine, 48_000);
    press(&mut app, "space");
    app.tick(20);
    render(&mut engine, 48_000 * 7 / 2)
}

/// A crash on the last step rings on over the loop point, as without a loop.
#[test]
fn a_crash_rings_through_the_loop_point() {
    let (looped, once) = (play_last_step_crash(true), play_last_step_crash(false));
    let after_wrap = &looped[48_000 * 2 * 2..];
    assert!(rms_db(after_wrap) > -45.0, "{} dB", rms_db(after_wrap));
    assert_eq!(bits(&looped), bits(&once));
}
