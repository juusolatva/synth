//! The instrument audition (`a`): a note with a fixed gate, repeats that
//! extend it, `:gate`, and everything that must end or clear it (PLAN.md 6.6).

use engine::Command;
use project::Project;

use super::fake_backend::Rig;
use super::instrument::{on_instrument, select_row};
use super::{press, sent, status, type_command};
use crate::view::AudioView;
use crate::{Action, App, default_song};

const MIDDLE_C: u8 = 60;

fn note_ons(app: &App) -> Vec<(u8, u8)> {
    sent(app)
        .iter()
        .filter_map(|c| match c {
            Command::NoteOn { track, pitch, .. } => Some((*track, *pitch)),
            _ => None,
        })
        .collect()
}

fn note_offs(app: &App) -> usize {
    sent(app)
        .iter()
        .filter(|c| matches!(c, Command::NoteOff { .. }))
        .count()
}

/// The default song with a second track (slot 2) whose clip uses a second pattern.
fn song_with_second_track() -> Project {
    let mut p = default_song();
    let mut pattern = p.patterns[0].clone();
    pattern.id = project::ids::PatternId(2);
    let mut track = p.tracks[0].clone();
    track.id = project::ids::TrackId(2);
    track.slot = project::ids::Slot(2);
    track.clips[0].pattern = pattern.id;
    p.patterns.push(pattern);
    p.tracks.push(track);
    p.recompute_next_id();
    p
}

#[test]
fn a_sends_note_on_for_edited_track_at_cursor_pitch() {
    let mut app = on_instrument();
    press(&mut app, "a");
    assert_eq!(note_ons(&app), [(0, MIDDLE_C)]);
    // The edited track follows the edited pattern: `}` moves to track 2.
    let mut app = App::recording(song_with_second_track());
    press(&mut app, "3");
    press(&mut app, "}");
    press(&mut app, "a");
    assert_eq!(note_ons(&app), [(2, MIDDLE_C)]);
    assert_eq!(app.view().instrument.unwrap().audition, Some(MIDDLE_C));
}

#[test]
fn octave_keys_change_audition_pitch() {
    let mut app = on_instrument();
    press(&mut app, "K");
    press(&mut app, "a");
    press(&mut app, "J");
    press(&mut app, "J");
    press(&mut app, "a");
    assert_eq!(note_ons(&app), [(0, MIDDLE_C + 12), (0, MIDDLE_C - 12)]);
}

#[test]
fn a_tap_sounds_for_the_hold_bridge_then_note_off() {
    // The 300 ms gate is shorter than the 700 ms bridge, so a tap lasts 700.
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    app.tick(1699);
    assert_eq!(note_offs(&app), 0, "still sounding");
    app.tick(1700);
    assert_eq!(note_offs(&app), 1);
    assert_eq!(app.view().instrument.unwrap().audition, None);
    app.tick(2000);
    assert_eq!(note_offs(&app), 1, "the note-off is sent once");
}

#[test]
fn repeat_extends_gate_without_second_note_on() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    app.tick(1200);
    press(&mut app, "a"); // an early repeat does not shorten the bridge (1700)
    app.tick(1600);
    press(&mut app, "a"); // key repeat: the gate now ends at 1900
    app.tick(1800);
    press(&mut app, "a"); // and now at 2100
    app.tick(2050);
    assert_eq!(note_ons(&app).len(), 1, "repeats do not retrigger");
    assert_eq!(note_offs(&app), 0, "the gate moved");
    app.tick(2100);
    assert_eq!(note_offs(&app), 1);
}

/// A held `a` on a desktop with a 500 ms repeat delay and 30 ms repeats
/// (GNOME and Cinnamon defaults): the first note sustains until the last
/// repeat plus the gate, and is never restarted.
#[test]
fn held_key_with_desktop_repeat_delay_sustains_the_first_note() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    for now in (1500..=2500).step_by(30) {
        app.tick(now);
        press(&mut app, "a");
    }
    assert_eq!(note_ons(&app).len(), 1, "the first note is never restarted");
    assert_eq!(note_offs(&app), 0, "and never cut while the key repeats");
    app.tick(2490 + 300);
    assert_eq!(note_offs(&app), 1, "it ends one gate after the last repeat");
}

/// A held audition on a 5 s gate, then `chord` on the row `label`, then `a`
/// again: the number of note-ons and note-offs sent in all.
fn audition_around_edit(label: &str, chord: &str) -> (usize, usize) {
    let mut app = on_instrument();
    type_command(&mut app, "gate 5000");
    app.tick(1000);
    press(&mut app, "a");
    select_row(&mut app, label);
    press(&mut app, chord);
    app.tick(1100);
    press(&mut app, "a");
    (note_ons(&app).len(), note_offs(&app))
}

#[test]
fn voices_change_ends_the_audition_so_the_next_a_sounds() {
    // The engine releases every held note when the voice count changes.
    let (ons, offs) = audition_around_edit("Voices", "h");
    assert_eq!((ons, offs), (2, 1));
}

#[test]
fn a_knob_edit_keeps_the_audition_going() {
    let (ons, offs) = audition_around_edit("Cutoff", "h");
    assert_eq!((ons, offs), (1, 0), "the repeat only extends the gate");
}

#[test]
fn a_whole_patch_swap_ends_the_audition() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    let patch = app.project.patches[0].clone();
    assert!(app.edit("swap", project::Edit::SetPatch { patch }, None));
    press(&mut app, "a");
    assert_eq!((note_ons(&app).len(), note_offs(&app)), (2, 1));
}

#[test]
fn gate_command_sets_and_clamps() {
    let mut app = on_instrument();
    type_command(&mut app, "gate 1000");
    app.tick(1000);
    press(&mut app, "a");
    app.tick(1999);
    assert_eq!(note_offs(&app), 0);
    app.tick(2000);
    assert_eq!(
        note_offs(&app),
        1,
        ":gate 1000 moves the note-off to 1000 ms"
    );
    assert_eq!(app.view().instrument.unwrap().gate_ms, 1000);
    type_command(&mut app, "gate 1");
    assert_eq!(app.gate_ms, 20);
    type_command(&mut app, "gate 99999");
    assert_eq!(app.gate_ms, 5000);
    type_command(&mut app, "gate soon");
    assert_eq!(app.gate_ms, 5000, "bad input changes nothing");
}

#[test]
fn gate_without_arg_reports_value() {
    let mut app = on_instrument();
    type_command(&mut app, "gate");
    assert_eq!(status(&app), "Gate 300 ms");
    type_command(&mut app, "gate 750");
    assert_eq!(status(&app), "Gate 750 ms");
    type_command(&mut app, "gate");
    assert_eq!(status(&app), "Gate 750 ms");
}

#[test]
fn no_audition_while_playing_shows_message() {
    let mut app = on_instrument();
    press(&mut app, "space");
    let before = sent(&app).len();
    press(&mut app, "a");
    assert!(note_ons(&app).is_empty());
    assert_eq!(sent(&app).len(), before, "nothing is sent");
    assert!(status(&app).contains("Stop playback to audition"));
}

#[test]
fn no_audition_without_engine_shows_status() {
    let mut app = App::new();
    press(&mut app, "3");
    press(&mut app, "a");
    assert_eq!(status(&app), "No audio");
    assert!(app.auditions.is_empty() && app.outbox.is_empty());
}

#[test]
fn playing_start_ends_audition_now() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    press(&mut app, "space");
    assert_eq!(note_offs(&app), 1, "ended when playback started");
    app.tick(1400);
    assert_eq!(note_offs(&app), 1, "and not again at the gate");
}

#[test]
fn switching_screen_does_not_cut_the_note() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a");
    press(&mut app, "2");
    app.tick(1200);
    assert_eq!(note_offs(&app), 0);
    app.tick(1700);
    assert_eq!(note_offs(&app), 1, "it ends at the gate");
}

#[test]
fn quit_sends_panic() {
    let mut app = on_instrument();
    press(&mut app, "a");
    app.dispatch(Action::Quit);
    assert!(app.should_quit);
    assert!(sent(&app).contains(&Command::Panic));
}

#[test]
fn device_rebuild_clears_auditions() {
    let mut rig = Rig::start(default_song(), []);
    rig.press("3");
    rig.press("a");
    assert_eq!(rig.app.auditions.len(), 1);
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(rig.app.auditions.is_empty(), "the new engine starts silent");
    assert!(matches!(rig.audio_view(), AudioView::Running { .. }));
}

#[test]
fn step_audition_still_200ms_and_retriggers() {
    let mut app = App::recording(default_song());
    app.tick(1000);
    press(&mut app, "enter"); // step on: auditioned
    app.tick(1100);
    press(&mut app, "enter"); // removed
    press(&mut app, "enter"); // on again, retriggered, off now due at 1300
    assert_eq!(note_ons(&app).len(), 2, "the step audition retriggers");
    app.tick(1299);
    assert_eq!(note_offs(&app), 0);
    app.tick(1300);
    assert_eq!(note_offs(&app), 1);
}

/// A step preview of a pitch a held `a` still sounds restarts the note with
/// the step's own 200 ms gate, not the held audition's longer one.
#[test]
fn step_preview_after_held_audition_keeps_its_own_gate() {
    let mut app = on_instrument();
    app.tick(1000);
    press(&mut app, "a"); // held audition, due at 1700
    press(&mut app, "2");
    app.tick(1100);
    press(&mut app, "enter"); // step on, same pitch: restarted, due at 1300
    assert_eq!(note_ons(&app).len(), 2, "the step preview retriggers");
    app.tick(1299);
    assert_eq!(note_offs(&app), 0);
    app.tick(1300);
    assert_eq!(note_offs(&app), 1, "the step's gate, not the hold bridge");
}

/// A held `a` that takes over a step preview of the same pitch starts its
/// hold, so it gets the bridge and survives until the first key repeat.
#[test]
fn held_audition_over_a_step_preview_gets_the_bridge() {
    let mut app = App::recording(default_song());
    app.tick(1000);
    press(&mut app, "enter"); // step preview, due at 1200
    press(&mut app, "3");
    app.tick(1100);
    press(&mut app, "a"); // held from here: due at 1800
    app.tick(1600);
    press(&mut app, "a"); // the first key repeat extends it to 1900
    assert_eq!(note_ons(&app).len(), 1, "the note keeps sounding");
    app.tick(1899);
    assert_eq!(note_offs(&app), 0);
    app.tick(1900);
    assert_eq!(note_offs(&app), 1);
}

/// Two overlapping auditions on one track: the screen shows the newer pitch.
#[test]
fn the_newest_audition_pitch_is_shown() {
    let mut app = on_instrument();
    press(&mut app, "a");
    press(&mut app, "K"); // an octave up
    press(&mut app, "a");
    assert_eq!(note_ons(&app), [(0, MIDDLE_C), (0, MIDDLE_C + 12)]);
    assert_eq!(app.view().instrument.unwrap().audition, Some(MIDDLE_C + 12));
}
