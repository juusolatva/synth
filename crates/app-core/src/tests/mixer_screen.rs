//! The Mixer screen's state and strip actions, driven by keys (M12 S8).

use project::edit::Edit;
use project::ids::{ReturnId, StripId, TrackId};
use project::model::{Output, ReturnModel, StripModel};

use super::{press, status, type_command};
use crate::{App, Area, MixerViewport, Screen, Viewport};

/// An app on the Mixer screen with `tracks` tracks and `returns` returns,
/// `strips` scrolling strips wide.
pub(super) fn mixer_app(tracks: usize, returns: usize, strips: u16) -> App {
    let mut app = App::new_song();
    for _ in 1..tracks {
        type_command(&mut app, "track");
    }
    for n in 0..returns {
        let ret = ReturnModel {
            id: ReturnId(app.project.alloc_id()),
            name: format!("Ret {}", n + 1),
            strip: StripModel::default(),
            slot: app.project.free_return_slot().unwrap(),
        };
        let index = app.project.mixer.returns.len();
        assert!(app.edit("Add return", Edit::AddReturn { index, ret }, None));
    }
    app.set_viewport(Viewport {
        mixer: MixerViewport {
            strips,
            ..MixerViewport::default()
        },
        ..Viewport::default()
    });
    press(&mut app, "4");
    for _ in 0..tracks + returns + 1 {
        press(&mut app, "h"); // the cursor starts on the newest track
    }
    app
}

pub(super) fn press_keys(app: &mut App, keys: &str) {
    for key in keys.split_whitespace() {
        press(app, key);
    }
}

fn track_id(app: &App, at: usize) -> TrackId {
    app.project.tracks[at].id
}

fn cursor(app: &App) -> StripId {
    app.ui.mixer.cursor
}

fn fader(app: &App, id: StripId) -> f32 {
    app.strip_fader_db(id)
}

#[test]
fn h_l_move_cursor_and_scroll_window() {
    let mut app = mixer_app(5, 2, 3);
    assert_eq!(app.view().screen, Screen::Mixer);
    assert_eq!(cursor(&app), StripId::Track(track_id(&app, 0)));
    press_keys(&mut app, "l l l");
    assert_eq!(cursor(&app), StripId::Track(track_id(&app, 3)));
    assert_eq!(
        app.ui.mixer.first, 1,
        "the window scrolled to keep it in view"
    );
    press_keys(&mut app, "l l l");
    assert_eq!(
        cursor(&app),
        StripId::Return(app.project.mixer.returns[1].id)
    );
    press_keys(&mut app, "l");
    assert_eq!(
        cursor(&app),
        StripId::Master,
        "the master is pinned after the returns"
    );
    press(&mut app, "l");
    assert_eq!(cursor(&app), StripId::Master, "stops at the end");
    press(&mut app, "h");
    assert_eq!(
        cursor(&app),
        StripId::Return(app.project.mixer.returns[1].id)
    );
    for _ in 0..10 {
        press(&mut app, "h");
    }
    assert_eq!(cursor(&app), StripId::Track(track_id(&app, 0)));
    assert_eq!(app.ui.mixer.first, 0);
    let view = app.view().mixer.unwrap();
    assert_eq!((view.first, view.total, view.strips.len()), (0, 7, 3));
}

#[test]
fn cursor_starts_at_edited_track_and_ui_track_follows() {
    let mut app = App::new_song();
    type_command(&mut app, "track");
    type_command(&mut app, "track");
    press(&mut app, "1");
    press(&mut app, "k");
    let second = track_id(&app, 1);
    assert_eq!(app.ui.track, Some(second));
    press(&mut app, "4");
    assert_eq!(cursor(&app), StripId::Track(second));
    press(&mut app, "l");
    assert_eq!(
        app.ui.track,
        Some(track_id(&app, 2)),
        "the edited track follows"
    );
    app.set_viewport(Viewport::default());
    press_keys(&mut app, "l l");
    assert_eq!(cursor(&app), StripId::Master);
    assert_eq!(
        app.ui.track,
        Some(track_id(&app, 2)),
        "unchanged on the master"
    );
}

#[test]
fn trackname_and_deltrack_act_on_cursor_track() {
    let mut app = mixer_app(3, 0, 8);
    press(&mut app, "l");
    type_command(&mut app, "trackname Bass");
    assert_eq!(app.project.tracks[1].name, "Bass");
    assert_eq!(app.project.tracks[0].name, "Track 1");
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 2);
    assert!(app.project.tracks.iter().all(|t| t.name != "Bass"));
}

#[test]
fn trackname_refused_on_return_and_master() {
    let mut app = mixer_app(2, 1, 8);
    let names: Vec<_> = app.project.tracks.iter().map(|t| t.name.clone()).collect();
    for steps in ["l l", "l"] {
        press_keys(&mut app, steps);
        type_command(&mut app, "trackname Nope");
        assert_eq!(status(&app), "select a track strip");
        type_command(&mut app, "deltrack");
        assert_eq!(status(&app), "select a track strip");
        assert_eq!(app.project.tracks.len(), 2);
    }
    let after: Vec<_> = app.project.tracks.iter().map(|t| t.name.clone()).collect();
    assert_eq!(names, after);
}

#[test]
fn three_key_round_trip_opens_instrument_of_cursor_track() {
    let mut app = mixer_app(3, 0, 8);
    press_keys(&mut app, "l l");
    let third = track_id(&app, 2);
    press(&mut app, "3");
    assert_eq!(app.edited_track().map(|t| t.id), Some(third));
    assert_eq!(app.view().screen, Screen::Instrument);
    press(&mut app, "4");
    assert_eq!(cursor(&app), StripId::Track(third), "back where it was");
}

#[test]
fn area_falls_back_to_level_on_strip_without_it() {
    let mut app = mixer_app(1, 1, 8);
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, Area::Inserts);
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, Area::Sends);
    press(&mut app, "l");
    assert_eq!(app.ui.mixer.area, Area::Level, "a return has no sends");
    press(&mut app, "J");
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, Area::Level, "Level, Inserts, then back");
    press(&mut app, "K");
    assert_eq!(app.ui.mixer.area, Area::Inserts);
    press_keys(&mut app, "h K");
    assert_eq!(app.ui.mixer.area, Area::Level);
    press(&mut app, "K");
    assert_eq!(app.ui.mixer.area, Area::Sends, "backwards from Level");
}

fn add_eq(app: &mut App, strip: StripId) {
    let edit = Edit::AddInsert {
        target: strip,
        index: app.insert_count(strip),
        insert: project::model::InsertModel::default(),
    };
    assert!(app.edit("Add insert", edit, None));
}

#[test]
fn editor_closed_when_leaving_mixer_and_keys_not_shadowed() {
    let mut app = mixer_app(1, 0, 8);
    let strip = cursor(&app);
    add_eq(&mut app, strip);
    press(&mut app, "e");
    assert!(app.ui.mixer.editor.is_some());
    assert_eq!(app.ui.mixer.area, Area::Inserts);
    press(&mut app, "m");
    assert!(
        !app.project.tracks[0].strip.mute,
        "the editor scope replaces Mixer"
    );
    press(&mut app, "?");
    let groups = app.view().help.unwrap().groups;
    assert!(groups.iter().any(|g| g.scope == crate::Scope::MixerEditor));
    press(&mut app, "esc");
    press(&mut app, "2");
    assert!(app.ui.mixer.editor.is_none());
    press(&mut app, "4");
    assert!(app.ui.mixer.editor.is_none(), "not open on return");
    press(&mut app, "e");
    press(&mut app, "esc");
    assert!(app.ui.mixer.editor.is_none());
    press(&mut app, "m");
    assert!(app.project.tracks[0].strip.mute, "Mixer keys work again");
    press(&mut app, "2");
    let before = app.ui.roll.cursor_pitch;
    press(&mut app, "j");
    assert_ne!(
        app.ui.roll.cursor_pitch, before,
        "j moves the Pattern cursor"
    );
}

#[test]
fn refusal_statuses() {
    let mut app = mixer_app(2, 1, 8);
    let project = app.project.clone();
    // The master.
    press_keys(&mut app, "l l l");
    assert_eq!(cursor(&app), StripId::Master);
    for (keys, why) in [
        ("-", "master has no trim/pan"),
        ("=", "master has no trim/pan"),
        ("H", "master has no trim/pan"),
        ("p", "master has no trim/pan"),
        ("o", "only tracks have an output"),
        ("m", "master cannot be muted"),
        ("s", "master cannot be soloed"),
        ("e", "no insert selected"),
    ] {
        app.ui.status = None;
        press(&mut app, keys);
        assert_eq!(status(&app), why, "{keys}");
    }
    // A return.
    press(&mut app, "h");
    for (keys, why) in [
        ("o", "only tracks have an output"),
        ("s", "returns are solo-safe"),
    ] {
        app.ui.status = None;
        press(&mut app, keys);
        assert_eq!(status(&app), why, "{keys}");
    }
    // A key-only track.
    press_keys(&mut app, "h o");
    app.ui.status = None;
    press(&mut app, "s");
    assert_eq!(status(&app), "key-only track: solo has no effect");
    press_keys(&mut app, "o");
    let mut expected = project;
    expected.tracks[1].strip.output = Output::Master;
    assert_eq!(app.project.mixer, expected.mixer);
    assert!(!app.project.tracks[1].strip.solo);
}

#[test]
fn cursor_repaired_after_delete_track_and_undo() {
    let mut app = mixer_app(3, 1, 8);
    press_keys(&mut app, "l l");
    let last = cursor(&app);
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 2);
    assert_ne!(cursor(&app), last);
    assert!(app.mixer_strip_ids().contains(&cursor(&app)));
    assert_eq!(
        app.ui.track,
        match cursor(&app) {
            StripId::Track(t) => Some(t),
            _ => app.ui.track,
        }
    );
    press(&mut app, "u");
    assert_eq!(app.project.tracks.len(), 3);
    assert!(app.mixer_strip_ids().contains(&cursor(&app)));
    // Delete from the Arrangement while the cursor is on the last strip.
    press_keys(&mut app, "l l");
    assert_eq!(cursor(&app), StripId::Master);
    press(&mut app, "1");
    type_command(&mut app, "deltrack");
    press(&mut app, "4");
    assert!(app.mixer_strip_ids().contains(&cursor(&app)));
}

#[test]
fn fader_keys_edit_master_and_tracks() {
    let mut app = mixer_app(2, 1, 8);
    let track = cursor(&app);
    press_keys(&mut app, "j j");
    assert_eq!(fader(&app, track), -2.0);
    press_keys(&mut app, "k");
    assert_eq!(fader(&app, track), -1.0);
    press_keys(&mut app, "shift-down shift-down");
    assert_eq!(fader(&app, track), -1.2);
    press_keys(&mut app, "shift-up");
    assert_eq!(fader(&app, track), -1.1);
    press_keys(&mut app, "l l");
    let ret = cursor(&app);
    press(&mut app, "j");
    assert_eq!(fader(&app, ret), -1.0, "returns have a fader");
    press(&mut app, "l");
    assert_eq!(cursor(&app), StripId::Master);
    press_keys(&mut app, "j j j");
    assert_eq!(app.project.mixer.master.fader_db, -3.0);
    assert!(app.is_dirty());
    press(&mut app, "u");
    assert_eq!(app.project.mixer.master.fader_db, 0.0);
    assert_eq!(fader(&app, track), -1.1, "other strips untouched");
}

#[test]
fn held_fader_key_is_one_undo_step() {
    let mut app = mixer_app(1, 0, 8);
    let track = cursor(&app);
    for ms in [0, 40, 80, 120] {
        app.set_now_ms(ms);
        press(&mut app, "j");
    }
    assert_eq!(fader(&app, track), -4.0);
    press(&mut app, "u");
    assert_eq!(fader(&app, track), 0.0);
    press(&mut app, "ctrl-r");
    assert_eq!(fader(&app, track), -4.0);
}

#[test]
fn zero_snaps_fader() {
    let mut app = mixer_app(1, 0, 8);
    let track = cursor(&app);
    press_keys(&mut app, "j j j 0");
    assert_eq!(fader(&app, track), 0.0);
    press_keys(&mut app, "k k");
    assert_eq!(fader(&app, track), 2.0);
    press(&mut app, "0");
    assert_eq!(fader(&app, track), 0.0);
}

#[test]
fn fader_steps_through_minus_inf_and_back() {
    let mut app = mixer_app(1, 0, 8);
    let track = cursor(&app);
    for _ in 0..61 {
        press(&mut app, "j");
    }
    assert_eq!(fader(&app, track), -120.0);
    press(&mut app, "k");
    assert_eq!(fader(&app, track), -60.0);
    let view = app.view().mixer.unwrap();
    assert_eq!(view.strips[0].fader_text, "-60.0");
    press_keys(&mut app, "j");
    assert_eq!(app.view().mixer.unwrap().strips[0].fader_text, "-inf");
}

#[test]
fn typed_fader_entry_sets_the_value() {
    let mut app = mixer_app(1, 0, 8);
    let track = cursor(&app);
    press(&mut app, "enter");
    assert!(app.ui.entry.is_some());
    assert!(app.view().mixer.unwrap().detail.starts_with("Fader (dB)>"));
    for c in "-12.5".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    press(&mut app, "enter");
    assert_eq!(fader(&app, track), -12.5);
    press(&mut app, "enter");
    app.dispatch_key(crate::KeyChord::char('x'));
    press(&mut app, "enter");
    assert_eq!(fader(&app, track), -12.5, "a bad entry changes nothing");
    press(&mut app, "enter");
    for c in "99".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    press(&mut app, "enter");
    assert_eq!(fader(&app, track), 6.0, "clamped to the range");
}

#[test]
fn pan_and_trim_keys_clamp() {
    let mut app = mixer_app(1, 1, 8);
    press_keys(&mut app, "H H");
    assert_eq!(app.project.tracks[0].strip.pan, -0.1);
    press(&mut app, "shift-right");
    assert_eq!(app.project.tracks[0].strip.pan, -0.09);
    for _ in 0..40 {
        press(&mut app, "L");
    }
    assert_eq!(app.project.tracks[0].strip.pan, 1.0);
    press(&mut app, "p");
    assert_eq!(app.project.tracks[0].strip.pan, 0.0);
    press_keys(&mut app, "- - -");
    assert_eq!(app.project.tracks[0].strip.trim_db, -3.0);
    for _ in 0..40 {
        press(&mut app, "=");
    }
    assert_eq!(app.project.tracks[0].strip.trim_db, 24.0);
    for _ in 0..100 {
        press(&mut app, "-");
    }
    assert_eq!(app.project.tracks[0].strip.trim_db, -60.0);
    press_keys(&mut app, "l");
    press(&mut app, "+");
    assert_eq!(app.project.mixer.returns[0].strip.trim_db, 1.0);
    press(&mut app, "u");
    assert_eq!(app.project.mixer.returns[0].strip.trim_db, 0.0);
}

#[test]
fn mute_solo_flags_and_refusals() {
    let mut app = mixer_app(2, 1, 8);
    press_keys(&mut app, "m");
    assert!(app.project.tracks[0].strip.mute);
    press(&mut app, "s");
    assert!(app.project.tracks[0].strip.solo);
    press_keys(&mut app, "m s");
    assert!(!app.project.tracks[0].strip.mute && !app.project.tracks[0].strip.solo);
    press_keys(&mut app, "l o");
    assert_eq!(app.project.tracks[1].strip.output, Output::None);
    press(&mut app, "s");
    assert_eq!(status(&app), "key-only track: solo has no effect");
    assert!(!app.project.tracks[1].strip.solo);
    press_keys(&mut app, "m");
    assert!(
        app.project.tracks[1].strip.mute,
        "a key-only track can be muted"
    );
    press_keys(&mut app, "l m");
    assert!(app.project.mixer.returns[0].strip.mute);
    press(&mut app, "s");
    assert_eq!(status(&app), "returns are solo-safe");
    assert!(!app.project.mixer.returns[0].strip.solo);
    press_keys(&mut app, "l m");
    assert_eq!(status(&app), "master cannot be muted");
    press(&mut app, "s");
    assert_eq!(status(&app), "master cannot be soloed");
}

#[test]
fn output_toggle_sets_key_only_and_undo() {
    let mut app = mixer_app(1, 0, 8);
    press(&mut app, "s");
    assert!(app.project.tracks[0].strip.solo);
    let before = app.project.clone();
    press(&mut app, "o");
    let strip = &app.project.tracks[0].strip;
    assert_eq!(strip.output, Output::None);
    assert!(!strip.solo, "a key-only track keeps no hidden solo");
    let view = app.view().mixer.unwrap();
    assert!(view.strips[0].key_only && view.strips[0].solo_disabled);
    press(&mut app, "o");
    assert_eq!(app.project.tracks[0].strip.output, Output::Master);
    assert!(!app.project.tracks[0].strip.solo);
    press_keys(&mut app, "u");
    assert_eq!(app.project.tracks[0].strip.output, Output::None);
    press_keys(&mut app, "u");
    assert_eq!(
        app.project, before,
        "one undo step restores output and solo"
    );
    assert!(app.project.tracks[0].strip.solo);
}

#[test]
fn clip_latch_keys_clear_the_cursor_strip_or_all() {
    let mut app = mixer_app(2, 0, 8);
    let first = app.strip_index(cursor(&app)).unwrap();
    let second = app.strip_index(StripId::Track(track_id(&app, 1))).unwrap();
    app.meters.slots[first].clip_latched = true;
    app.meters.slots[second].clip_latched = true;
    assert!(app.view().mixer.unwrap().strips[0].meter.clipped);
    press(&mut app, "c");
    assert!(!app.meters.slots[first].clip_latched);
    assert!(
        app.meters.slots[second].clip_latched,
        "only the cursor strip"
    );
    press(&mut app, "C");
    assert!(!app.meters.slots[second].clip_latched);
}

#[test]
fn arrangement_m_and_s_toggle_track_flags_with_named_status() {
    let mut app = App::new_song();
    type_command(&mut app, "trackname Kick");
    press(&mut app, "1");
    press(&mut app, "M");
    assert!(app.project.tracks[0].strip.mute);
    assert_eq!(status(&app), "Track Kick muted");
    press(&mut app, "M");
    assert_eq!(status(&app), "Track Kick unmuted");
    press(&mut app, "s");
    assert!(app.project.tracks[0].strip.solo);
    assert_eq!(status(&app), "Track Kick soloed");
    press(&mut app, "s");
    assert_eq!(status(&app), "Track Kick unsoloed");
    let row = &app.view().arrangement.unwrap().tracks[0];
    assert!(!row.muted && !row.soloed);
    press(&mut app, "m");
    assert_eq!(status(&app), "Clip muted", "m is still the clip");
    assert!(!app.project.tracks[0].strip.mute);
    press(&mut app, "u");
    press(&mut app, "M");
    assert!(app.view().arrangement.unwrap().tracks[0].muted);
}

#[test]
fn arrangement_key_only_solo_refused() {
    let mut app = mixer_app(1, 0, 8);
    press(&mut app, "o");
    press(&mut app, "1");
    press(&mut app, "s");
    assert_eq!(status(&app), "key-only track: solo has no effect");
    assert!(!app.project.tracks[0].strip.solo);
}

#[test]
fn set_pan_and_fader_by_value_for_a_pointing_device() {
    let mut app = mixer_app(1, 0, 8);
    let track = cursor(&app);
    app.mixer_set_pan(track, 0.333, false);
    assert_eq!(app.project.tracks[0].strip.pan, 0.33);
    app.mixer_set_fader_db(track, -6.0, true);
    assert_eq!(fader(&app, track), -6.0);
    app.mixer_select(StripId::Master, Area::Inserts);
    assert_eq!(cursor(&app), StripId::Master);
    assert_eq!(app.ui.mixer.area, Area::Inserts);
    app.mixer_select(track, Area::Sends);
    assert_eq!(app.ui.mixer.area, Area::Sends);
    app.mixer_select(StripId::Master, Area::Sends);
    assert_eq!(app.ui.mixer.area, Area::Level, "no sends on the master");
}

#[test]
fn the_editor_narrows_the_strips_and_keeps_the_cursor_in_view() {
    let mut app = mixer_app(12, 0, 8);
    app.set_viewport(Viewport {
        mixer: MixerViewport {
            strips: 8,
            strips_with_editor: 3,
            ..MixerViewport::default()
        },
        ..Viewport::default()
    });
    for key in ["l", "l", "l"] {
        press(&mut app, key);
    }
    for key in ["a", "j", "j", "enter", "e"] {
        press(&mut app, key);
    }
    let view = app.view().mixer.unwrap();
    assert_eq!(view.strips.len(), 3);
    assert!(view.strips.iter().any(|s| s.selected), "cursor strip shown");
    let editor_x = view.layout.editor_x.unwrap();
    assert_eq!(editor_x, view.layout.master_x + crate::STRIP_PITCH);
    press(&mut app, "e");
    let view = app.view().mixer.unwrap();
    assert_eq!(view.layout.editor_x, None);
    assert_eq!(view.strips.len(), 8);
}
