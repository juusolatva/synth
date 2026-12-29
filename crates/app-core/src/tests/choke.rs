//! The choke group row of the Channel page: keys, typed entry, the note
//! under it, what reaches the engine, and the file.

use engine::offline::{RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineConfig};
use project::edit::Edit;
use project::ids::{KitId, Slot, TrackId};
use project::model::{InstrumentRef, KitSpec, Project, Track};

use super::mirror::{check, mirror};
use super::pointer_channel::{bare_snare, click, keys, part};
use super::translate_kit::{add_basic_kit, set_instrument};
use super::{cleanup, note, press, render, running, sent, status, temp_path, type_command};
use crate::{Action, App, ChannelRow, InstPage, RowPart, default_song, load_song};

/// On the Choke group row of the Snare.
fn on_choke() -> App {
    let mut app = bare_snare();
    keys(&mut app, "j j j");
    app
}

/// The group of the pad at `pad` of the edited track's kit.
fn group(app: &App, pad: usize) -> u8 {
    app.edited_kit().expect("a kit").pads[pad].choke
}

/// The choke row's value and the note under it.
fn shown(app: &App) -> (String, String) {
    let channel = app.view().instrument.unwrap().channel.unwrap();
    let at = channel
        .rows
        .iter()
        .position(|r| r.row == Some(ChannelRow::Choke))
        .expect("the row");
    let note = &channel.rows[at + 1];
    assert_eq!(note.row, None, "the note is not selectable");
    (channel.rows[at].value_text.clone(), note.label.clone())
}

const SNARE: usize = 1;

#[test]
fn the_keys_step_the_group_and_stop_at_both_ends() {
    let mut app = on_choke();
    assert_eq!(shown(&app), ("none".into(), "cuts off no other pad".into()));
    keys(&mut app, "h H 0");
    assert_eq!((group(&app, SNARE), app.history.undo_len()), (0, 0));
    keys(&mut app, "l L");
    assert_eq!(group(&app, SNARE), 2);
    keys(&mut app, "H h h");
    assert_eq!(group(&app, SNARE), 0);
    keys(&mut app, &"l ".repeat(12));
    assert_eq!(group(&app, SNARE), 8, "no wrap");
    keys(&mut app, "0");
    assert_eq!(group(&app, SNARE), 0);
}

#[test]
fn held_steps_are_one_undo_step_that_names_the_pad() {
    let mut app = on_choke();
    keys(&mut app, "l l l");
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(status(&app), "Undo: Snare: Choke group");
    assert_eq!(group(&app, SNARE), 0);
    press(&mut app, "ctrl-r");
    assert_eq!(status(&app), "Redo: Snare: Choke group");
    assert_eq!(group(&app, SNARE), 3);
    // Another pad's group is a step of its own.
    keys(&mut app, "K l");
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn enter_types_a_group() {
    let mut app = on_choke();
    keys(&mut app, "enter 5");
    let entry = app.view().instrument.unwrap().entry;
    assert_eq!(entry.as_deref(), Some("Choke group (0-8, 0 is none)> 5"));
    press(&mut app, "enter");
    assert_eq!(group(&app, SNARE), 5);
    keys(&mut app, "enter 5 enter");
    assert_eq!(app.history.undo_len(), 1, "no change, no step");
    keys(&mut app, "enter - enter");
    assert_eq!(status(&app), "Choke group: Not a number: -");
    assert_eq!(group(&app, SNARE), 5);
    keys(&mut app, "enter 9 9 enter");
    assert_eq!(group(&app, SNARE), 8, "clamped, as other typed values are");
    keys(&mut app, "enter 0 enter");
    assert_eq!(group(&app, SNARE), 0);
}

#[test]
fn the_note_names_the_others_of_the_group() {
    let mut app = on_choke();
    keys(&mut app, "l");
    let (value, text) = shown(&app);
    assert_eq!(value, "1");
    assert_eq!(text, "cuts and is cut by Closed Hi-hat and 1 more");
    keys(&mut app, "l");
    assert_eq!(shown(&app).1, "no other pad is in group 2");
    // The closed hi-hat has one other in its group, named whole.
    keys(&mut app, "K");
    assert_eq!(shown(&app).1, "cuts and is cut by Open Hi-hat");
}

#[test]
fn mute_and_send_keys_work_from_the_row_and_a_synth_has_none() {
    let mut app = on_choke();
    keys(&mut app, "m");
    let patch = app.edited_patch_spec().unwrap().id;
    assert!(app.pad_is_muted(patch));
    keys(&mut app, "x b p");
    assert_eq!(group(&app, SNARE), 0);
    keys(&mut app, "S");
    assert_eq!(app.channel_row(patch), ChannelRow::AddSend);

    let mut synth = App::recording(default_song());
    keys(&mut synth, "3 f");
    let channel = synth.view().instrument.unwrap().channel.unwrap();
    assert!(
        channel
            .rows
            .iter()
            .all(|r| r.row != Some(ChannelRow::Choke))
    );
}

#[test]
fn a_second_click_on_the_row_types_as_enter_does() {
    let mut app = bare_snare();
    let row = part(ChannelRow::Choke, RowPart::Body);
    click(&mut app, row);
    assert!(app.ui.entry.is_none(), "the first click only selects");
    click(&mut app, row);
    keys(&mut app, "3 enter");
    assert_eq!(group(&app, SNARE), 3);
    assert_eq!(app.ui.instrument.page, InstPage::Channel);
}

fn second_track(kit: KitId) -> Edit {
    Edit::AddTrack {
        index: 1,
        track: Track {
            id: TrackId(900),
            instrument: InstrumentRef::DrumKit(kit),
            slot: Slot(1),
            ..Track::default()
        },
    }
}

/// The default song on the factory kit, fed to a real engine, with a second
/// track on the same kit.
fn two_tracks() -> (App, KitId) {
    let mut app = App::mirrored(default_song());
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    edits.push(second_track(kit));
    assert!(app.edit("Setup", Edit::Group(edits), None));
    app.flush();
    (app, kit)
}

fn set_choke(app: &mut App, kit: KitId, choke: u8) {
    let note = app.project.kit(kit).expect("the kit").pads[SNARE].note;
    let edit = Edit::SetPadChoke { kit, note, choke };
    assert!(app.edit("Choke group", edit, None), "{:?}", app.ui.status);
}

/// The snare's group in the engine, on both tracks.
fn held(app: &mut App) -> [Option<u8>; 2] {
    check(app);
    let engine = &mirror(app).engine;
    [0, 1].map(|slot| engine.pad_choke(slot, SNARE as u8))
}

#[test]
fn every_track_on_the_kit_gets_the_group_and_nothing_else() {
    let mut app = App::recording(default_song());
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    edits.push(second_track(kit));
    assert!(app.edit("Setup", Edit::Group(edits), None));
    app.flush();
    let before = sent(&app).len();
    set_choke(&mut app, kit, 4);
    app.flush();
    let cmds: Vec<_> = sent(&app)[before..]
        .iter()
        .filter(|c| !matches!(c, Command::BatchBegin | Command::BatchEnd))
        .collect();
    let want = [0, 1].map(|track| Command::SetPadChoke {
        track,
        pad: SNARE as u8,
        group: 4,
    });
    assert_eq!(cmds, want.iter().collect::<Vec<_>>());

    let (mut app, kit) = two_tracks();
    set_choke(&mut app, kit, 4);
    assert_eq!(held(&mut app), [Some(4); 2]);
    press(&mut app, "u");
    assert_eq!(held(&mut app), [Some(0); 2]);
    press(&mut app, "ctrl-r");
    assert_eq!(held(&mut app), [Some(4); 2]);
}

/// A key names the kit's pad, not its sound: a kit with the same sounds on the
/// same notes is another one.
#[test]
fn quick_steps_on_two_kits_that_share_a_sound_are_two_undo_steps() {
    let mut app = on_choke();
    let first = app.edited_kit().expect("a kit").clone();
    let other = KitId(901);
    let twin = Edit::AddKit {
        kit: KitSpec {
            id: other,
            ..first.clone()
        },
    };
    let edits = Edit::Group(vec![twin, second_track(other)]);
    assert!(app.edit("Setup", edits, None), "{:?}", app.ui.status);
    app.history.clear();
    let groups = |app: &App| {
        [first.id, other].map(|id| app.project.kit(id).expect("the kit").pads[SNARE].choke)
    };

    keys(&mut app, "l");
    app.ui.track = Some(TrackId(900));
    keys(&mut app, "l l");
    assert_eq!(groups(&app), [1, 2]);
    assert_eq!(app.history.undo_len(), 2);
    press(&mut app, "u");
    assert_eq!(groups(&app), [1, 0]);
}

/// Changes and instrument swaps that wait for a full queue arrive in order.
#[test]
fn the_last_group_wins_behind_a_blocked_queue() {
    let (mut app, kit) = two_tracks();
    let synth = InstrumentRef::Synth(app.project.patches[0].id);
    app.recorder.as_mut().unwrap().room = 0;
    set_choke(&mut app, kit, 2);
    let away = set_instrument(&app, 1, synth);
    assert!(app.edit("Synth", away, None));
    set_choke(&mut app, kit, 3);
    let back = set_instrument(&app, 1, InstrumentRef::DrumKit(kit));
    assert!(app.edit("Kit", back, None));
    set_choke(&mut app, kit, 6);
    set_choke(&mut app, kit, 7);
    app.recorder.as_mut().unwrap().room = usize::MAX;
    app.flush();
    assert_eq!(held(&mut app), [Some(7); 2]);
}

/// The default song's track on the kit, a crash and then a kick on beat 2.
fn cymbal_song() -> Project {
    let mut app = App::with_project(default_song(), None);
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    assert!(app.edit("Kit", Edit::Group(edits), None));
    let pattern = app.project.patterns[0].id;
    for (id, (tick, pitch)) in [(0, 49), (960, 36)].into_iter().enumerate() {
        let note = note(1000 + id as u64, tick, 240, pitch);
        assert!(app.edit("Note", Edit::AddNote { pattern, note }, None));
    }
    app.project.clone()
}

const FRAMES: usize = 96_000;

fn exported(project: &Project) -> Vec<f32> {
    let mut sink = VecSink::default();
    render_project(project, &RenderOptions::default(), &mut sink, None).expect("render");
    sink.samples.truncate(FRAMES * 2);
    sink.samples
}

fn played(app: &mut App, engine: &mut Engine) -> Vec<f32> {
    let latency = engine.latency_frames();
    press(app, "space");
    let mut out = render(engine, FRAMES + latency);
    out.drain(..latency * 2);
    out
}

#[test]
fn a_changed_group_is_saved_and_exports_as_it_plays() {
    // Playback must not depend on how fast the crash is calculated.
    let _bank = engine::crash::prepare_blocking(48_000);
    let song = cymbal_song();
    let kit = song.drum_kits[0].id;
    let path = temp_path("choke");
    let mut app = App::with_project(song.clone(), None);
    type_command(&mut app, &format!("w {}", path.display()));
    let version = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).expect("the file");
        text.split_once("version:").expect("a version").1[..4].to_owned()
    };
    let old_version = version(&path);

    // The crash and the kick in one group, changed in the running app.
    let (mut live, mut engine) = running(song.clone());
    for note in [36, 49] {
        let edit = Edit::SetPadChoke {
            kit,
            note,
            choke: 2,
        };
        assert!(live.edit("Choke group", edit, None));
        live.flush();
        // The queue of this engine is drained by rendering.
        render(&mut engine, 64);
    }
    let heard = played(&mut live, &mut engine);
    type_command(&mut live, &format!("w! {}", path.display()));
    let loaded = load_song(&path).expect("the saved song loads");
    assert_eq!(version(&path), old_version, "no new file version");
    cleanup(&path);
    assert_eq!(loaded.drum_kits, live.project.drum_kits);
    assert!(exported(&loaded) == heard, "export equals playback");
    assert!(exported(&song) != heard, "the crash is cut");

    let (mut engine, handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    live.attach_audio(handle, "another device".into());
    assert!(played(&mut live, &mut engine) == heard, "a rebuilt device");
}

/// The help's "here" has no notes, so its keys have to name the row.
#[test]
fn the_help_on_the_row_says_what_the_keys_do_to_the_group() {
    let mut app = on_choke();
    press(&mut app, "?");
    let groups = app.view().help.expect("help").groups;
    let shown: Vec<_> = groups.iter().flat_map(|g| &g.entries).collect();
    for (action, text) in [
        (Action::ParamCoarseUp, "Choke group up"),
        (Action::ParamCoarseDown, "Choke group down"),
        (Action::ParamFineUp, "Choke group up"),
        (Action::ParamFineDown, "Choke group down"),
        (Action::ParamDefault, "No choke group"),
        (Action::ParamEnterValue, "Type a choke group"),
    ] {
        let found = shown.iter().find(|e| e.action == action).expect("bound");
        assert_eq!(found.description, text, "{action:?}");
    }
}
