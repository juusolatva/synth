//! The Mixer screen's view model, layout and keymap entries (M12 S8).

use project::edit::Edit;
use project::ids::StripId;
use project::model::{EffectKind, InsertModel, SendModel, Tap};

use super::mixer_screen::{mixer_app, press_keys};
use super::press;
use crate::{
    Action, App, Area, Keymap, Mode, Scope, StripKind, fader_cap_row, fader_db_at_row, scale_fill,
};

fn view(app: &App) -> crate::MixerView {
    app.view().mixer.expect("the Mixer is shown")
}

/// `(kind, label, name)` of a strip.
fn identity(s: &crate::StripView) -> (StripKind, &str, &str) {
    (s.kind, s.label.as_str(), s.name.as_str())
}

fn fields_app() -> App {
    let mut app = mixer_app(2, 1, 8);
    app.project.tracks[0].name = "Kick".into();
    app.project.tracks[0].strip.pan = -0.3;
    app.project.tracks[1].strip.pan = 1.0;
    app.project.tracks[1].strip.output = project::model::Output::None;
    app.project.tracks[1].strip.mute = true;
    app.project.mixer.master.fader_db = -3.0;
    app
}

#[test]
fn view_strip_fields_for_track_return_master() {
    let v = view(&fields_app());
    assert_eq!((v.first, v.total, v.strips.len()), (0, 3, 3));
    assert_eq!(v.divider_before, Some(2));
    let kick = &v.strips[0];
    assert_eq!(identity(kick), (StripKind::Track, "1", "Kick"));
    assert_eq!(
        (kick.selected, kick.muted, kick.solo_disabled),
        (true, false, false)
    );
    assert_eq!(
        (kick.pan_text.as_str(), kick.fader_text.as_str()),
        ("L30", "0.0")
    );
    let ret = &v.strips[2];
    assert_eq!(identity(ret), (StripKind::Return, "R1", "Ret 1"));
    assert_eq!((ret.solo_disabled, ret.sends.len()), (true, 0));
    assert_eq!(ret.pan_text, "C");
}

#[test]
fn view_strip_fields_for_key_only_track_and_master() {
    let v = view(&fields_app());
    let second = &v.strips[1];
    assert_eq!(second.pan_text, "R100");
    assert_eq!(
        (second.muted, second.key_only, second.solo_disabled),
        (true, true, true)
    );
    let master = &v.master;
    assert_eq!(identity(master), (StripKind::Master, "M", "Master"));
    assert_eq!(
        (master.pan_text.as_str(), master.fader_text.as_str()),
        ("", "-3.0")
    );
    let flags = (master.muted, master.soloed, master.solo_disabled);
    assert_eq!((flags, master.sends.len()), ((false, false, true), 0));
}

#[test]
fn meter_view_eighths_and_band_edges() {
    let mut app = mixer_app(1, 0, 8);
    let slot = app
        .strip_index(StripId::Track(app.project.tracks[0].id))
        .unwrap();
    {
        let m = &mut app.meters.slots[slot];
        m.peak_db = [-60.0, 6.0];
        m.hold[0].peak_hold_db = -12.0;
        m.hold[1].peak_hold_db = 0.0;
        m.gr_db = 12.0;
        m.clip_latched = true;
    }
    let meter = &view(&app).strips[0].meter;
    // 12 meter rows less the clip row: 11 bar rows of 8 eighths.
    let got = (meter.rows, meter.fill_eighths, meter.hold_eighth);
    assert_eq!(got, (11, [0, 88], [64, 80]));
    let bands = (meter.yellow_from, meter.red_from, meter.gr_eighths);
    assert_eq!(bands, (64, 76, 44), "12 dB of 24 fills half");
    assert!(meter.clipped);
    app.meters.slots[slot].peak_db = [-13.0, -2.0];
    let meter = &view(&app).strips[0].meter;
    assert!(meter.fill_eighths[0] < meter.yellow_from);
    assert!(meter.fill_eighths[1] >= meter.red_from);
    app.meters.slots[slot].gr_db = 100.0;
    assert_eq!(view(&app).strips[0].meter.gr_eighths, 88, "capped");
}

#[test]
fn fader_over_flag_above_zero_db() {
    let mut app = mixer_app(1, 0, 8);
    let strip = StripId::Track(app.project.tracks[0].id);
    for (db, over, text) in [
        (0.0, false, "0.0"),
        (0.1, true, "0.1"),
        (6.0, true, "6.0"),
        (-3.0, false, "-3.0"),
    ] {
        app.mixer_set_fader_db(strip, db, false);
        let s = &view(&app).strips[0];
        assert_eq!((s.fader_over, s.fader_text.as_str()), (over, text), "{db}");
        assert_eq!(s.fader_fill, scale_fill(db));
        assert_eq!(s.zero_db_fill, scale_fill(0.0));
    }
    assert!(view(&app).strips[0].zero_db_fill < view(&app).strips[0].fader_fill + 1.0);
    app.mixer_set_fader_db(strip, -89.0, false);
    assert_eq!(view(&app).strips[0].fader_text, "-89.0");
    app.mixer_set_fader_db(strip, -90.0, false);
    assert_eq!(view(&app).strips[0].fader_text, "-inf");
}

#[test]
fn layout_geometry_for_hit_testing() {
    let app = mixer_app(3, 2, 8);
    let layout = view(&app).layout;
    assert_eq!((layout.strip_width, layout.strip_pitch), (11, 12));
    assert_eq!(layout.master_x, 96);
    assert_eq!(
        layout.divider_x,
        [35, 95],
        "before the first return, before the master"
    );
    let rows = layout.rows;
    assert_eq!((rows.name, rows.flags, rows.pan, rows.db), (0, 1, 2, 3));
    assert_eq!(
        (rows.insert_first, rows.send_first, rows.meter_top),
        (4, 8, 10)
    );
    assert_eq!(rows.meter_rows, 12);
    for col in [
        layout.flag_cells.mute,
        layout.flag_cells.solo,
        layout.flag_cells.key_only,
        layout.fader_col,
        layout.pan_cols.1,
        layout.meter_cols.1,
        layout.gr_col,
    ] {
        assert!(u16::from(col) < layout.strip_width, "inside the strip");
    }
    let bar_rows = 11;
    for row in 0..bar_rows {
        let db = fader_db_at_row(row, bar_rows);
        assert_eq!(fader_cap_row(scale_fill(db), bar_rows), row);
    }
    let s = &view(&app).strips[0];
    let cap = fader_cap_row(s.fader_fill, bar_rows);
    let zero = fader_cap_row(s.zero_db_fill, bar_rows);
    assert_eq!(cap, zero, "a 0 dB fader sits on the 0 dB tick row");
    assert_eq!(
        zero, 1,
        "0 dB lights the second row of 11, as the meter does"
    );
}

#[test]
fn scrolled_window_hides_the_divider_when_no_track_precedes_it() {
    let mut app = mixer_app(3, 2, 2);
    press_keys(&mut app, "l l l");
    let v = view(&app);
    assert_eq!((v.first, v.strips.len()), (2, 2));
    assert_eq!(
        (v.strips[0].kind, v.divider_before),
        (StripKind::Track, Some(1))
    );
    press(&mut app, "l");
    let v = view(&app);
    assert_eq!(v.first, 3);
    assert_eq!(v.divider_before, None, "both visible strips are returns");
    assert_eq!(v.layout.divider_x, [23]);
}

/// One track with six inserts (one of each kind) and three sends.
fn full_strip_app() -> App {
    let mut app = mixer_app(1, 6, 8);
    let strip = StripId::Track(app.project.tracks[0].id);
    let kinds = [
        EffectKind::Eq,
        EffectKind::Filter,
        EffectKind::Compressor,
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Drive,
    ];
    for (index, kind) in kinds.into_iter().enumerate() {
        let insert = InsertModel {
            kind,
            ..InsertModel::default()
        };
        let target = strip;
        assert!(app.edit(
            "Add insert",
            Edit::AddInsert {
                target,
                index,
                insert
            },
            None
        ));
    }
    for index in 0..3 {
        let to = app.project.mixer.returns[index].id;
        let send = SendModel {
            to,
            level_db: -12.0,
            pre_fader: index == 1,
        };
        let track = app.project.tracks[0].id;
        assert!(app.edit(
            "Add send",
            Edit::AddSend {
                target: StripId::Track(track),
                index,
                send
            },
            None
        ));
    }
    app
}

fn labels(s: &crate::StripView) -> Vec<&'static str> {
    s.inserts.iter().map(|i| i.kind_label).collect()
}

#[test]
fn insert_window_follows_the_selection() {
    let mut app = full_strip_app();
    press(&mut app, "J");
    assert_eq!(view(&app).area, Area::Inserts);
    let s = view(&app).strips.remove(0);
    assert_eq!(
        (labels(&s), s.insert_more),
        (vec!["EQ", "FL", "CP", "DL"], 2)
    );
    assert!(s.inserts[0].selected);
    press_keys(&mut app, "j j j j j");
    let s = view(&app).strips.remove(0);
    assert_eq!(
        (app.ui.mixer.insert, labels(&s)),
        (5, vec!["CP", "DL", "RV", "DR"])
    );
    assert!(s.inserts[3].selected, "the selection is always visible");
    let detail = view(&app).detail;
    assert!(detail.contains("insert 6/6 Drive"), "{detail}");
}

#[test]
fn the_modulation_effects_have_their_own_labels() {
    let labels = [EffectKind::Chorus, EffectKind::Phaser, EffectKind::Tremolo]
        .map(crate::mixer_view::kind_label);
    assert_eq!(labels, ["CH", "PH", "TR"]);
}

#[test]
fn send_window_follows_the_selection() {
    let mut app = full_strip_app();
    press_keys(&mut app, "J J j j");
    let s = view(&app).strips.remove(0);
    assert_eq!((s.sends.len(), s.send_more), (2, 1));
    assert_eq!(
        (s.sends[1].name.as_str(), s.sends[1].level_text.as_str()),
        ("Ret", " -12")
    );
    assert_eq!(
        (s.sends[1].selected, s.sends[1].pre, s.sends[0].pre),
        (true, false, true)
    );
    let detail = view(&app).detail;
    assert!(detail.contains("send 3/3"), "{detail}");
}

#[test]
fn key_and_listen_show_on_the_insert_slot_and_detail() {
    let mut app = mixer_app(2, 0, 8);
    let ids: Vec<_> = app.project.tracks.iter().map(|t| t.id).collect();
    app.project.tracks[0].name = "Kick".into();
    let mut comp = InsertModel {
        kind: EffectKind::Compressor,
        ..InsertModel::default()
    };
    comp.sidechain = Some(project::model::SidechainModel {
        track: ids[0],
        tap: Tap::PreFader,
    });
    comp.params.insert("key_listen".into(), 1.0);
    app.project.tracks[1].strip.inserts.push(comp);
    press(&mut app, "l");
    press(&mut app, "J");
    let slot = &view(&app).strips[1].inserts[0];
    assert_eq!(slot.key.as_deref(), Some("Kick"));
    assert!(slot.listen && slot.selected);
    assert!(
        view(&app).detail.contains("key Kick pre (listen)"),
        "{}",
        view(&app).detail
    );
}

#[test]
fn keymap_toml_round_trip_includes_mixer() {
    let km = Keymap::default_keymap();
    let again = Keymap::from_toml(&km.to_toml()).unwrap();
    assert_eq!(km, again);
    let mixer = km.bindings(Mode::Normal, Scope::Mixer);
    assert!(mixer.iter().any(|(_, a)| *a == Action::MixerDown));
    let editor = km.bindings(Mode::Normal, Scope::MixerEditor);
    assert!(editor.iter().any(|(_, a)| *a == Action::MixerEditorClose));
    assert!(km.to_toml().contains("[normal.mixer_editor]"));
    for action in Action::ALL.into_iter().filter(|a| a.is_mixer()) {
        assert!(km.is_bound(action), "{action}");
    }
    for key in ["-", "=", "+"] {
        let chord = key.parse().unwrap();
        assert_eq!(
            km.lookup(Mode::Normal, &[Scope::Global], chord),
            None,
            "the global master fader keys are retired"
        );
    }
}

#[test]
fn every_mixer_action_has_help_text() {
    let mut app = mixer_app(1, 0, 8);
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    let mixer = help.iter().find(|g| g.scope == Scope::Mixer).unwrap();
    let editor_only = |a: &Action| {
        let km = Keymap::default_keymap();
        let in_scope = |scope| {
            let bindings = km.bindings(Mode::Normal, scope);
            bindings.iter().any(|(_, b)| b == a)
        };
        in_scope(Scope::MixerEditor) && !in_scope(Scope::Mixer)
    };
    for action in Action::ALL
        .into_iter()
        .filter(|a| a.is_mixer() && !editor_only(a))
    {
        let entry = mixer.entries.iter().find(|e| e.action == action);
        let entry = entry.unwrap_or_else(|| panic!("{action} is not in the help"));
        assert!(!entry.description.is_empty() && !entry.chords.is_empty());
    }
    assert!(mixer.entries.iter().any(|e| e.chords == "h/left"));
    // The editor's own keys are listed while it is open.
    press_keys(&mut app, "? a enter");
    press_keys(&mut app, "e ?");
    let help = app.view().help.unwrap().groups;
    let editor = help.iter().find(|g| g.scope == Scope::MixerEditor).unwrap();
    for action in Action::ALL.into_iter().filter(editor_only) {
        let entry = editor.entries.iter().find(|e| e.action == action);
        let entry = entry.unwrap_or_else(|| panic!("{action} is not in the editor help"));
        assert!(!entry.description.is_empty() && !entry.chords.is_empty());
    }
    for action in Action::ALL.into_iter().filter(|a| a.is_mixer()) {
        assert!(!action.description().is_empty(), "{action}");
    }
}
