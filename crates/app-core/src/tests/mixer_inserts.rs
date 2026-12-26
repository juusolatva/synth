//! The Mixer's inserts: picker, windows, remove, move, bypass, the key
//! source picker and the parameter editor, driven by keys (M12 S9).

use engine::effects::param_descs;
use project::edit::Edit;
use project::ids::{MAX_INSERTS, StripId};
use project::model::{EffectKind, InsertModel, SidechainModel, Tap};

use super::mixer_screen::{mixer_app, press_keys};
use super::{press, status, type_command};
use crate::App;

const KINDS: [EffectKind; 10] = [
    EffectKind::Eq,
    EffectKind::Filter,
    EffectKind::Compressor,
    EffectKind::Delay,
    EffectKind::Reverb,
    EffectKind::Drive,
    EffectKind::Cabinet,
    EffectKind::Chorus,
    EffectKind::Phaser,
    EffectKind::Tremolo,
];

/// Adds an insert of `KINDS[kind]` to the cursor strip through the picker.
fn add_kind(app: &mut App, kind: usize) {
    press(app, "a");
    for _ in 0..kind {
        press(app, "j");
    }
    press(app, "enter");
}

fn inserts(app: &App) -> Vec<InsertModel> {
    app.strip_inserts(app.ui.mixer.cursor).to_vec()
}

fn kinds(app: &App) -> Vec<EffectKind> {
    inserts(app).iter().map(|i| i.kind).collect()
}

fn key_of(app: &App) -> Option<SidechainModel> {
    inserts(app).iter().find_map(|i| i.sidechain)
}

/// Two tracks; the cursor on the first, which gets a compressor.
fn compressor_app() -> App {
    let mut app = mixer_app(2, 0, 8);
    add_kind(&mut app, 2);
    app
}

#[test]
fn add_insert_picker_adds_each_kind() {
    let mut app = mixer_app(1, 1, 8);
    // A strip holds fewer inserts than there are kinds: the rest are added
    // after an undo has made room.
    for (n, kind) in KINDS.iter().enumerate() {
        if n >= MAX_INSERTS {
            press(&mut app, "u");
        }
        press(&mut app, "a");
        assert_eq!(app.view().picker.unwrap().title, "Insert");
        assert_eq!(app.view().picker.unwrap().items.len(), KINDS.len());
        for _ in 0..n {
            press(&mut app, "j");
        }
        press(&mut app, "enter");
        let added = inserts(&app).pop().unwrap();
        assert_eq!(added.kind, *kind);
        assert!(added.params.is_empty(), "defaults are not saved");
        assert!(!added.bypass && added.sidechain.is_none());
        assert_eq!(
            app.ui.mixer.insert as usize,
            n.min(MAX_INSERTS - 1),
            "the new insert is selected"
        );
    }
    let mut want = KINDS[..MAX_INSERTS - 1].to_vec();
    want.extend(KINDS.last());
    assert_eq!(kinds(&app), want);
    // A return and the master take inserts the same way.
    press(&mut app, "u");
    press_keys(&mut app, "l");
    assert_eq!(
        app.ui.mixer.cursor,
        StripId::Return(app.project.mixer.returns[0].id)
    );
    add_kind(&mut app, 4);
    assert_eq!(app.project.mixer.returns[0].strip.inserts.len(), 1);
    press_keys(&mut app, "l");
    assert_eq!(app.ui.mixer.cursor, StripId::Master);
    add_kind(&mut app, 2);
    assert_eq!(
        app.project.mixer.master.inserts[0].kind,
        EffectKind::Compressor
    );
    press(&mut app, "esc");
}

#[test]
fn ninth_insert_refused_with_status() {
    let mut app = mixer_app(1, 0, 8);
    for _ in 0..8 {
        add_kind(&mut app, 0);
    }
    let before = app.project.clone();
    let steps = app.history.undo_len();
    app.ui.status = None;
    press(&mut app, "a");
    assert_eq!(status(&app), "strip has 8 inserts");
    assert!(app.ui.picker.is_none());
    assert_eq!(
        (app.project == before, app.history.undo_len()),
        (true, steps)
    );
}

#[test]
fn insert_and_send_selection_scrolls_window() {
    let mut app = mixer_app(1, 5, 8);
    for _ in 0..8 {
        add_kind(&mut app, 0);
    }
    press(&mut app, "J");
    press(&mut app, "J");
    for _ in 0..5 {
        press_keys(&mut app, "a enter");
    }
    assert_eq!(app.project.tracks[0].strip.sends.len(), 5);
    let visible = |app: &App| {
        let strip = &app.view().mixer.unwrap().strips[0];
        let inserts: Vec<bool> = strip.inserts.iter().map(|i| i.selected).collect();
        let sends: Vec<bool> = strip.sends.iter().map(|s| s.selected).collect();
        (inserts, sends, strip.insert_more, strip.send_more)
    };
    // Sends: the newest send is selected and in the two-row window.
    let (_, sends, _, more) = visible(&app);
    assert_eq!(
        (sends.len(), sends.iter().filter(|s| **s).count(), more),
        (2, 1, 3)
    );
    assert_eq!(app.ui.mixer.send_first, 3);
    press_keys(&mut app, "k k k k");
    assert_eq!((app.ui.mixer.send, app.ui.mixer.send_first), (0, 0));
    assert!(visible(&app).1[0], "the first send is selected and shown");
    // Inserts: eight in a four-row window.
    press(&mut app, "K");
    assert_eq!(app.ui.mixer.insert, 7);
    let (inserts, _, more, _) = visible(&app);
    assert_eq!((inserts.len(), more), (4, 4));
    assert!(inserts[3], "the last insert is selected and shown");
    for _ in 0..7 {
        press(&mut app, "k");
        assert_eq!(visible(&app).0.iter().filter(|s| **s).count(), 1);
    }
    assert_eq!((app.ui.mixer.insert, app.ui.mixer.insert_first), (0, 0));
    assert!(app.view().mixer.unwrap().detail.contains("insert 1/8"));
}

#[test]
fn remove_and_move_insert_keep_key_and_undo() {
    let mut app = mixer_app(2, 0, 8);
    for kind in [0, 2, 5] {
        add_kind(&mut app, kind);
    }
    // Key the compressor (the second insert) from track 2, before its fader.
    press_keys(&mut app, "J k S j enter");
    let key = SidechainModel {
        track: app.project.tracks[1].id,
        tap: Tap::PreFader,
    };
    assert_eq!(app.ui.mixer.insert, 1);
    assert_eq!(app.project.tracks[0].strip.inserts[1].sidechain, Some(key));
    let steps = app.history.undo_len();

    press(&mut app, ">");
    assert_eq!(
        kinds(&app),
        [EffectKind::Eq, EffectKind::Drive, EffectKind::Compressor]
    );
    assert_eq!(app.ui.mixer.insert, 2, "the selection follows the insert");
    assert_eq!(key_of(&app), Some(key), "and so does its key");
    press(&mut app, ">");
    assert_eq!(app.ui.mixer.insert, 2, "stops at the end");
    assert_eq!(app.history.undo_len(), steps + 1);
    press_keys(&mut app, "< <");
    assert_eq!(app.ui.mixer.insert, 0);
    assert_eq!(app.project.tracks[0].strip.inserts[0].sidechain, Some(key));
    assert_eq!(app.history.undo_len(), steps + 3);

    let before = app.project.clone();
    press(&mut app, "x");
    assert_eq!(kinds(&app), [EffectKind::Eq, EffectKind::Drive]);
    assert!(
        app.project
            .sidechain_users(app.project.tracks[1].id)
            .is_empty()
    );
    press(&mut app, "u");
    assert_eq!(app.project, before, "undo restores the insert and its key");
    assert_eq!(key_of(&app), Some(key));
}

#[test]
fn bypass_toggle_edit() {
    let mut app = compressor_app();
    app.ui.status = None;
    press(&mut app, "b");
    assert!(!inserts(&app)[0].bypass, "b acts on the Inserts area");
    assert_eq!(status(&app), "");
    press(&mut app, "J");
    let steps = app.history.undo_len();
    press(&mut app, "b");
    assert!(inserts(&app)[0].bypass);
    assert!(app.view().mixer.unwrap().strips[0].inserts[0].bypassed);
    press(&mut app, "b");
    assert!(!inserts(&app)[0].bypass);
    assert_eq!(app.history.undo_len(), steps + 2);
    press(&mut app, "u");
    assert!(inserts(&app)[0].bypass);
    // Without an insert there is nothing to bypass, remove or move.
    press_keys(&mut app, "l");
    for key in ["b", "x", "<", ">", "e", "S"] {
        app.ui.status = None;
        press(&mut app, key);
        assert_eq!(status(&app), "no insert selected", "{key}");
    }
}

/// The compressor under edit, with the editor open on its first parameter.
pub(super) fn editing_app() -> App {
    let mut app = compressor_app();
    press(&mut app, "e");
    assert!(app.ui.mixer.editor.is_some());
    app
}

fn param(app: &App, key: &str) -> Option<f32> {
    inserts(app)[0].params.get(key).copied()
}

#[test]
fn the_rate_row_of_a_synced_sweep_says_synced_and_keeps_the_rate() {
    for kind in [7, 8, 9] {
        let mut app = mixer_app(1, 0, 8);
        add_kind(&mut app, kind);
        press(&mut app, "e");
        let rate = |app: &App| {
            app.view().mixer.unwrap().editor.unwrap().rows[0]
                .value_text
                .clone()
        };
        let free = rate(&app);
        assert!(free.ends_with("Hz"), "{free}");
        press(&mut app, "j");
        press(&mut app, "l");
        assert_eq!(rate(&app), "synced", "{:?}", KINDS[kind]);
        press(&mut app, "0");
        assert_eq!(rate(&app), free);
    }
}

#[test]
fn editor_param_keys_step_clamp_and_default_removes_key() {
    let mut app = editing_app();
    let view = app.view().mixer.unwrap().editor.unwrap();
    assert_eq!(view.title, "Compressor 1/1 on Track 1");
    assert_eq!(view.rows.len(), param_descs(EffectKind::Compressor).len());
    assert_eq!(
        (view.rows[0].label.as_str(), view.rows[0].is_default),
        ("Threshold", true)
    );
    assert_eq!(param(&app, "threshold_db"), None);

    press(&mut app, "l");
    assert_eq!(
        param(&app, "threshold_db"),
        Some(-17.0),
        "coarse step is 1 dB"
    );
    press(&mut app, "H");
    assert_eq!(
        param(&app, "threshold_db"),
        Some(-17.1),
        "fine step is a tenth"
    );
    assert_eq!(
        app.view().mixer.unwrap().editor.unwrap().rows[0].value_text,
        "-17.1 dB"
    );
    press(&mut app, "0");
    assert_eq!(
        param(&app, "threshold_db"),
        None,
        "the default removes the key"
    );
    let steps = app.history.undo_len();
    press(&mut app, "0");
    assert_eq!(
        app.history.undo_len(),
        steps,
        "already the default: no edit"
    );
    for _ in 0..80 {
        press(&mut app, "h");
    }
    assert_eq!(
        param(&app, "threshold_db"),
        Some(-60.0),
        "clamped to the range"
    );
    // Rows: j moves down, a log row steps by a factor, a stepped row by 1.
    press(&mut app, "j");
    press(&mut app, "l");
    let ratio = param(&app, "ratio").unwrap();
    assert!(ratio > 4.0 && ratio < 4.5, "{ratio}");
    for _ in 0..40 {
        press(&mut app, "l");
    }
    assert_eq!(param(&app, "ratio"), Some(20.0));
    for _ in 0..20 {
        press(&mut app, "k");
    }
    assert_eq!(app.ui.mixer.editor.unwrap().row, 0);
    for _ in 0..20 {
        press(&mut app, "j");
    }
    assert_eq!(app.ui.mixer.editor.unwrap().row, 8, "stops at the last row");
}

#[test]
fn editor_picks_a_cabinet_amp_and_undoes_it() {
    let mut app = mixer_app(1, 0, 8);
    add_kind(&mut app, 6);
    press(&mut app, "e");
    for _ in 0..5 {
        press(&mut app, "j");
    }
    let shown = |app: &App| {
        let editor = app.view().mixer.unwrap().editor.unwrap();
        let row = &editor.rows[5];
        (row.label.clone(), row.value_text.clone())
    };
    assert_eq!(shown(&app), ("Amp".to_owned(), "None".to_owned()));
    press(&mut app, "l");
    assert_eq!(param(&app, "amp"), Some(1.0));
    assert_eq!(shown(&app).1, "Clean");
    press(&mut app, "u");
    assert_eq!(param(&app, "amp"), None);
}

#[test]
fn editor_typed_entry_for_insert_param() {
    let mut app = editing_app();
    press_keys(&mut app, "enter");
    assert_eq!(
        app.view().mixer.unwrap().editor.unwrap().entry.as_deref(),
        Some("Threshold (dB)> ")
    );
    for c in "-24.5".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    press(&mut app, "enter");
    assert_eq!(param(&app, "threshold_db"), Some(-24.5));
    // Out of range is clamped; a half-typed number is refused.
    press(&mut app, "enter");
    for c in "-200".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    press(&mut app, "enter");
    assert_eq!(param(&app, "threshold_db"), Some(-60.0));
    press(&mut app, "enter");
    app.dispatch_key(crate::KeyChord::char('-'));
    press(&mut app, "enter");
    assert_eq!(param(&app, "threshold_db"), Some(-60.0));
    assert!(
        status(&app).starts_with("Threshold: Not a number"),
        "{}",
        status(&app)
    );
    // Percent parameters are typed x100.
    let mix = param_descs(EffectKind::Compressor)
        .iter()
        .position(|d| d.key == "mix")
        .unwrap();
    for _ in 0..mix {
        press(&mut app, "j");
    }
    press(&mut app, "enter");
    for c in "35".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    press(&mut app, "enter");
    assert_eq!(param(&app, "mix"), Some(0.35));
    // The editor is still open, and one undo reverts the last entry only.
    assert!(app.ui.mixer.editor.is_some());
    press(&mut app, "u");
    assert_eq!(param(&app, "mix"), None);
    assert_eq!(param(&app, "threshold_db"), Some(-60.0));
}

#[test]
fn editor_coalesces_held_key() {
    let mut app = editing_app();
    let steps = app.history.undo_len();
    for _ in 0..6 {
        press(&mut app, "l");
    }
    assert_eq!(param(&app, "threshold_db"), Some(-12.0));
    assert_eq!(
        app.history.undo_len(),
        steps + 1,
        "one undo step for a held key"
    );
    press(&mut app, "j");
    press(&mut app, "l");
    assert_eq!(
        app.history.undo_len(),
        steps + 2,
        "another parameter, another step"
    );
    app.set_now_ms(app.now_ms + 5000);
    press(&mut app, "k");
    press(&mut app, "l");
    assert_eq!(
        app.history.undo_len(),
        steps + 3,
        "a pause starts a new step"
    );
    press(&mut app, "u");
    assert_eq!(param(&app, "threshold_db"), Some(-12.0));
    press(&mut app, "u");
    press(&mut app, "u");
    assert_eq!(param(&app, "threshold_db"), None);
}

#[test]
fn editor_reset_after_a_step_is_its_own_undo_step() {
    let mut app = editing_app();
    press(&mut app, "l");
    let stepped = param(&app, "threshold_db");
    press(&mut app, "l");
    let stepped_twice = param(&app, "threshold_db");
    assert_ne!(stepped, stepped_twice);
    press(&mut app, "0");
    assert_eq!(param(&app, "threshold_db"), None);
    press(&mut app, "u");
    assert_eq!(
        param(&app, "threshold_db"),
        stepped_twice,
        "undo only the reset"
    );
}

#[test]
fn editor_bypass_and_sidechain_keys_and_close() {
    let mut app = editing_app();
    press(&mut app, "b");
    assert!(inserts(&app)[0].bypass);
    assert!(app.view().mixer.unwrap().editor.unwrap().bypassed);
    press(&mut app, "S");
    assert_eq!(app.view().picker.unwrap().title, "Key");
    press_keys(&mut app, "j j enter");
    let key = key_of(&app).unwrap();
    assert_eq!(
        (key.track, key.tap),
        (app.project.tracks[1].id, Tap::PostFader)
    );
    let view = app.view().mixer.unwrap().editor.unwrap();
    assert_eq!(view.key.as_deref(), Some("Track 2 post"));
    assert!(app.ui.mixer.editor.is_some(), "the editor stays open");
    press(&mut app, "esc");
    assert!(app.ui.mixer.editor.is_none());
    // `go_to` closes the editor too.
    press(&mut app, "e");
    press(&mut app, "2");
    assert!(app.ui.mixer.editor.is_none());
}

/// Track 1 (cursor) has a compressor; `S` opens its key picker.
fn sidechain_items(app: &mut App) -> Vec<String> {
    press(app, "S");
    app.view().picker.expect("the key picker").items
}

#[test]
fn sidechain_picker_lists_other_tracks_only() {
    let mut app = mixer_app(3, 1, 8);
    add_kind(&mut app, 2);
    let items = sidechain_items(&mut app);
    assert_eq!(
        items,
        [
            "None",
            "Track 2 pre",
            "Track 2 post",
            "Track 3 pre",
            "Track 3 post"
        ]
    );
    press(&mut app, "esc");
    // A return or the master may be keyed by any track.
    press_keys(&mut app, "l l l");
    add_kind(&mut app, 2);
    let items = sidechain_items(&mut app);
    assert_eq!(items.len(), 1 + 2 * 3);
    assert!(items.contains(&"Track 1 pre".to_owned()));
}

#[test]
fn sidechain_self_key_not_offered() {
    let mut app = mixer_app(2, 0, 8);
    app.project.tracks[0].name = "Kick".into();
    app.project.tracks[1].name = "Bass".into();
    press_keys(&mut app, "l");
    add_kind(&mut app, 2);
    let items = sidechain_items(&mut app);
    assert!(items.iter().all(|i| !i.starts_with("Bass")), "{items:?}");
    assert!(items.iter().any(|i| i == "Kick post"));
    // The current key is preselected when the picker opens again.
    press_keys(&mut app, "j j enter");
    assert_eq!(sidechain_items(&mut app).len(), 3);
    assert_eq!(app.view().picker.unwrap().selected, 2);
    // "None" clears it.
    press_keys(&mut app, "k k enter");
    assert_eq!(key_of(&app), None);
}

#[test]
fn sidechain_cycle_shows_status_and_leaves_project() {
    let mut app = mixer_app(2, 0, 8);
    add_kind(&mut app, 2);
    press_keys(&mut app, "S j j enter"); // track 1 keyed by track 2, post
    press_keys(&mut app, "l");
    add_kind(&mut app, 2);
    let before = app.project.clone();
    let steps = app.history.undo_len();
    app.ui.status = None;
    press_keys(&mut app, "S j j enter"); // track 2 keyed by track 1, post: a loop
    assert_eq!(app.project, before, "a cycle changes nothing");
    assert_eq!(app.history.undo_len(), steps);
    assert!(status(&app).starts_with("Sidechain:"), "{}", status(&app));
    assert!(status(&app).contains("cycle"), "{}", status(&app));
    assert!(app.status_is_error());
}

#[test]
fn non_compressor_refuses_sidechain_picker() {
    let mut app = mixer_app(2, 0, 8);
    add_kind(&mut app, 3);
    let before = app.project.clone();
    app.ui.status = None;
    press(&mut app, "S");
    assert_eq!(status(&app), "only a compressor takes a key");
    assert!(app.ui.picker.is_none());
    assert_eq!(app.project, before);
    // The edit itself refuses a key on a delay too.
    let target = app.project.tracks[0].id;
    let key = SidechainModel {
        track: app.project.tracks[1].id,
        tap: Tap::PostFader,
    };
    let edit = Edit::SetInsertSidechain {
        target: StripId::Track(target),
        index: 0,
        sidechain: Some(key),
    };
    assert!(!app.edit("Sidechain", edit, None));
}

#[test]
fn delete_track_keeps_working_with_the_new_keys() {
    let mut app = mixer_app(2, 0, 8);
    press_keys(&mut app, "l");
    add_kind(&mut app, 2);
    press_keys(&mut app, "S j enter h");
    assert_eq!(
        app.project.sidechain_users(app.project.tracks[0].id).len(),
        1
    );
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 1);
    assert!(status(&app).contains("1 sidechain key"), "{}", status(&app));
    press(&mut app, "u");
    assert_eq!(
        app.project.sidechain_users(app.project.tracks[0].id).len(),
        1
    );
}
