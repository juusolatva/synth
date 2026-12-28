//! The M13b Done-when (PLAN.md section 9): a snare compressed and sent to a
//! reverb without changing the other pads, and a drive on a synth sound, made
//! with key actions only on a real in-process engine, then undone, redone,
//! saved and reloaded.

use project::ids::StripId;
use project::model::{EffectKind, Project, StripModel};

use super::drum_song::readme_loop_keys;
use super::kit_ops::choose;
use super::mixer_screen::press_keys;
use super::mixer_song::{Rig, SR, assert_mixers_equal, render_song, rms_db};
use super::{cleanup, press, temp_path, type_command};
use crate::default_song;

const KICK: u8 = 36;
const SNARE: u8 = 38;

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|x| x.to_bits()).collect()
}

fn silent(samples: &[f32]) -> bool {
    samples.iter().all(|x| x.abs() < 1e-6)
}

/// The patch of the sound the Instrument screen edits, and its channel.
fn edited_channel(r: &Rig) -> (&str, StripModel) {
    let patch = r.app.edited_patch_spec().expect("a patch");
    let channel = r.app.project.channels.get(&patch.id);
    (&patch.name, channel.cloned().unwrap_or_default())
}

/// The song with only the drum hits on `pitch`.
fn only(p: &Project, pitch: u8) -> Project {
    let mut p = p.clone();
    for pattern in &mut p.patterns {
        pattern.notes.retain(|n| n.pitch == pitch);
    }
    p
}

fn without_channels(p: &Project) -> Project {
    let mut p = p.clone();
    p.channels.clear();
    p
}

/// A drum track with a kick on beats 1 and 3 and a snare on 2 and 4.
fn add_kick_and_snare(r: &mut Rig) {
    r.command("track", 1);
    let steps = r.app.history.undo_len();
    choose(&mut r.app, "Drum Kit");
    r.finish("Drum Kit", steps, 1);
    r.step("2", 0);
    let [_, kick, snare, _] = readme_loop_keys();
    r.step(&kick, 2);
    r.step(&snare, 2);
}

/// A compressor with a lower threshold on the snare, and a send to a new
/// reverb return.
fn compress_and_send_the_snare(r: &mut Rig) {
    r.step("k 3 J f", 0);
    assert_eq!(edited_channel(r).0, "Snare");
    r.step("i j j enter", 1);
    r.step("enter", 0);
    r.step("enter - 4 0 enter", 1);
    r.step("esc", 0);
    r.command("return", 1);
    r.step("S enter", 1);
    r.step("enter - 6 enter", 1);
    let (_, channel) = edited_channel(r);
    assert_eq!(channel.inserts[0].kind, EffectKind::Compressor);
    assert_eq!(channel.inserts[0].params["threshold_db"], -40.0);
    assert_eq!(channel.sends[0].level_db, -6.0);
    assert_eq!(r.app.project.channels.len(), 1);
}

/// The kick sounds as without channels; the snare does not, and rings on in
/// the reverb.
fn only_the_snare_changes(p: &Project) {
    let whole = render_song(p);
    assert!(whole.iter().all(|x| x.is_finite()));

    let kick = only(p, KICK);
    let (with, without) = (render_song(&kick), render_song(&without_channels(&kick)));
    assert!(!silent(&with));
    assert_eq!(with.len(), without.len());
    let apart = with.iter().zip(&without).map(|(a, b)| (a - b).abs());
    assert!(apart.fold(0.0, f32::max) < 1e-6, "the kick changed");

    let snare = only(p, SNARE);
    let (with, without) = (render_song(&snare), render_song(&without_channels(&snare)));
    assert_ne!(bits(&with), bits(&without));
    // Between the snare on beat 2 (0.5 s) and the one on beat 4 (1.5 s).
    let tail = |s: &[f32]| rms_db(&s[SR as usize * 2..SR as usize * 14 / 10 * 2]);
    let (wet, dry) = (tail(&with), tail(&without));
    assert!(wet > -80.0 && wet > dry + 20.0, "{wet} dB against {dry} dB");
}

/// The snare's send follows its track: muted, nothing reaches the reverb.
fn muting_the_track_silences_the_reverb(r: &mut Rig) {
    r.step("4", 0);
    r.cursor_to(StripId::Track(r.track("Track 2")));
    r.step("m", 1);
    assert!(silent(&render_song(&r.app.project)));
    r.step("m", 1);
}

/// A synth track with two notes and a drive on its sound.
fn drive_a_synth(r: &mut Rig) {
    r.command("track", 1);
    r.command("newpat 1", 1);
    r.step("2 enter l l l l enter", 2);
    let clean = render_song(&r.app.project);
    // The Instrument screen is still on its Channel page.
    r.step("3 i j j j j j enter", 1);
    assert_eq!(edited_channel(r).1.inserts[0].kind, EffectKind::Drive);
    assert_eq!(r.app.project.channels.len(), 2);
    assert_ne!(bits(&render_song(&r.app.project)), bits(&clean));
}

fn undo_all_and_redo(r: &mut Rig) {
    let end = r.app.project.clone();
    let steps = r.app.history.undo_len();
    for _ in 0..steps {
        press(&mut r.app, "u");
    }
    assert_eq!(r.app.project, default_song());
    r.check_mirror();
    for _ in 0..steps {
        press(&mut r.app, "ctrl-r");
    }
    assert_eq!(r.app.project, end);
    r.check_mirror();
}

fn save_and_reload(r: &mut Rig) {
    let path = temp_path("channel-song");
    type_command(&mut r.app, &format!("w {}", path.display()));
    assert!(!r.app.status_is_error());
    let saved = std::fs::read_to_string(&path).unwrap();
    // The factory kit has the calculated crash, which needs version 10.
    assert!(saved.contains("version: 10"), "{saved}");
    let fresh = Rig::load(&path);
    assert_eq!(fresh.app.project, r.app.project);
    assert_mixers_equal(&fresh.engine.mixer_state(), &r.engine.mixer_state());
    assert_eq!(fresh.engine.mixer_state().subs.len(), 2);
    let (a, b) = (render_song(&r.app.project), render_song(&fresh.app.project));
    assert_eq!(bits(&a), bits(&b));
    cleanup(&path);
}

#[test]
fn a_snare_and_a_synth_get_effects_of_their_own_and_survive_undo_and_reload() {
    let mut r = Rig::new();
    add_kick_and_snare(&mut r);
    compress_and_send_the_snare(&mut r);
    only_the_snare_changes(&r.app.project);
    muting_the_track_silences_the_reverb(&mut r);
    drive_a_synth(&mut r);
    undo_all_and_redo(&mut r);
    save_and_reload(&mut r);
}

/// The README's "give the snare its own reverb" keys and its shared reverb
/// tip, after its drum loop.
#[test]
fn the_readme_reverb_keys_give_pads_reverb() {
    let mut r = Rig::new();
    type_command(&mut r.app, "track");
    for script in &readme_loop_keys() {
        press_keys(&mut r.app, script);
    }
    press_keys(&mut r.app, "3 J f i j j j j enter");
    let (name, channel) = edited_channel(&r);
    assert_eq!(name, "Snare");
    assert_eq!(channel.inserts[0].kind, EffectKind::Reverb);
    assert_ne!(
        bits(&render_song(&r.app.project)),
        bits(&render_song(&without_channels(&r.app.project)))
    );

    press_keys(&mut r.app, "J R S enter");
    let (name, channel) = edited_channel(&r);
    assert_eq!(name, "Kick");
    let shared = &r.app.project.mixer.returns[0];
    assert_eq!(shared.strip.inserts[0].kind, EffectKind::Reverb);
    assert_eq!(channel.sends[0].to, shared.id);
    assert!(!r.app.status_is_error());
}
