//! Regressions from the review of the Mixer screen (M12 PR B): stale editor
//! and selection after the project changes under the UI, no-op commands,
//! `:track` on the Mixer, the help overlay with the editor open, and the
//! meters when the audio is gone.

use project::edit::Edit;
use project::ids::StripId;
use project::model::{EffectKind, InsertModel};

use super::fake_backend::Rig;
use super::mixer_screen::{mixer_app, press_keys};
use super::{press, type_command};
use crate::{App, Area, Scope, default_song};

fn add_insert(app: &mut App, strip: StripId, kind: EffectKind) {
    let insert = InsertModel {
        kind,
        ..InsertModel::default()
    };
    let index = app.insert_count(strip);
    let edit = Edit::AddInsert {
        target: strip,
        index,
        insert,
    };
    assert!(app.edit("Add insert", edit, None));
}

fn inserts_of(app: &mut App, track: usize, count: usize) -> StripId {
    let strip = StripId::Track(app.project.tracks[track].id);
    for _ in 0..count {
        add_insert(app, strip, EffectKind::Eq);
    }
    strip
}

#[test]
fn undo_and_redo_close_the_insert_editor() {
    let mut app = mixer_app(1, 0, 8);
    let strip = StripId::Track(app.project.tracks[0].id);
    add_insert(&mut app, strip, EffectKind::Compressor);
    add_insert(&mut app, strip, EffectKind::Eq);
    // Move the compressor to slot 1, then edit slot 0: the Eq.
    press_keys(&mut app, "J >");
    press_keys(&mut app, "k e");
    assert_eq!(app.ui.mixer.editor.map(|e| e.index), Some(0));
    press(&mut app, "u");
    assert!(app.ui.mixer.editor.is_none(), "undo closed the editor");
    assert_eq!(
        app.project.tracks[0].strip.inserts[0].kind,
        EffectKind::Compressor
    );
    press_keys(&mut app, "e");
    assert!(app.ui.mixer.editor.is_some());
    press(&mut app, "ctrl-r");
    assert!(app.ui.mixer.editor.is_none(), "redo closed the editor");
}

#[test]
fn repeating_the_pan_law_or_return_name_pushes_no_undo_step() {
    let mut app = mixer_app(1, 1, 8);
    type_command(&mut app, "panlaw -3");
    let steps = app.history.undo_len();
    type_command(&mut app, "panlaw -3");
    assert_eq!(app.history.undo_len(), steps, "the default law again");
    type_command(&mut app, "panlaw -6");
    assert_eq!(app.history.undo_len(), steps + 1);
    type_command(&mut app, "panlaw -6");
    assert_eq!(app.history.undo_len(), steps + 1);
    type_command(&mut app, "returnname Hall");
    let steps = app.history.undo_len();
    type_command(&mut app, "returnname Hall");
    assert_eq!(app.history.undo_len(), steps, "the same name again");
}

#[test]
fn repaired_cursor_starts_on_the_first_insert_and_window() {
    let mut app = mixer_app(2, 0, 8);
    inserts_of(&mut app, 0, 6);
    inserts_of(&mut app, 1, 8);
    press_keys(&mut app, "J j j j j j");
    assert_eq!(app.ui.mixer.insert, 5);
    assert!(app.ui.mixer.insert_first > 0, "the window scrolled");
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 1);
    let ui = &app.ui.mixer;
    assert_eq!(ui.area, Area::Inserts);
    assert_eq!((ui.insert, ui.insert_first), (0, 0));
    assert_eq!((ui.send, ui.send_first), (0, 0));
}

#[test]
fn new_track_on_the_mixer_takes_the_cursor() {
    let mut app = mixer_app(1, 0, 8);
    type_command(&mut app, "track");
    let new = app.project.tracks[1].id;
    assert_eq!(app.ui.mixer.cursor, StripId::Track(new));
    assert_eq!(app.ui.track, Some(new));
    // From a return strip the cursor moves too, and stays in step with ui.track.
    press_keys(&mut app, "R");
    assert!(matches!(app.ui.mixer.cursor, StripId::Return(_)));
    type_command(&mut app, "track");
    let newest = app.project.tracks[2].id;
    assert_eq!(app.ui.mixer.cursor, StripId::Track(newest));
    assert_eq!(app.ui.track, Some(newest));
}

#[test]
fn help_with_the_editor_open_lists_only_the_scopes_in_effect() {
    let mut app = mixer_app(1, 0, 8);
    inserts_of(&mut app, 0, 1);
    press_keys(&mut app, "J e ?");
    let groups = app.view().help.unwrap().groups;
    let scopes: Vec<Scope> = groups.iter().map(|g| g.scope).collect();
    assert_eq!(scopes, [Scope::MixerEditor, Scope::Global, Scope::Mouse]);
    let global = &groups[1];
    assert!(
        global
            .entries
            .iter()
            .all(|e| e.chords.split('/').all(|c| c != "esc")),
        "esc closes the editor, it is not Global's mode key here"
    );
    // Closed again: the Mixer table is back and esc is listed under Global.
    press_keys(&mut app, "? e");
    press_keys(&mut app, "?");
    let groups = app.view().help.unwrap().groups;
    assert_eq!(groups[0].scope, Scope::Mixer);
}

#[test]
fn meters_go_dark_while_the_audio_is_lost() {
    let mut rig = Rig::start(default_song(), []);
    rig.fake
        .script
        .extend((0..3).map(|_| Err("gone".to_owned())));
    rig.press("enter");
    rig.run(100);
    assert!(
        rig.app.meters.master().peak_db[0] > crate::app::METER_FLOOR_DB,
        "the note is audible"
    );
    rig.unplug();
    rig.run_until(100, Rig::is_recovering);
    rig.run(20);
    assert_eq!(
        rig.app.meters,
        crate::meter_state::MeterState::default(),
        "no frozen bars while the stream is down"
    );
}
