//! The Mixer's sends and returns, and `:return`, `:delreturn`,
//! `:returnname` and `:panlaw` (M12 S9).

use project::Edit;
use project::ids::StripId;
use project::model::{EffectKind, PanLaw, SendModel};

use super::mixer_screen::{mixer_app, press_keys};
use super::{press, status, type_command};
use crate::App;

fn sends(app: &App, track: usize) -> Vec<(String, f32, bool)> {
    let ret_name = |id| {
        let ret = app.project.mixer.returns.iter().find(|r| r.id == id);
        ret.map(|r| r.name.clone()).unwrap_or_default()
    };
    app.project.tracks[track]
        .strip
        .sends
        .iter()
        .map(|s| (ret_name(s.to), s.level_db, s.pre_fader))
        .collect()
}

/// Two tracks and two returns; the cursor on track 1, in the Sends area.
fn sends_app() -> App {
    let mut app = mixer_app(2, 2, 8);
    press_keys(&mut app, "J J");
    app
}

#[test]
fn return_add_and_delete_group_with_sends_undo() {
    let mut app = mixer_app(2, 0, 8);
    let start = app.history.undo_len();
    press(&mut app, "R");
    let ret = &app.project.mixer.returns[0];
    assert_eq!(ret.name, "Reverb 1");
    assert_eq!(ret.slot.0, 0);
    let reverb = &ret.strip.inserts[0];
    assert_eq!(reverb.kind, EffectKind::Reverb);
    assert_eq!(reverb.params.get("wet"), Some(&1.0));
    assert_eq!(reverb.params.get("dry"), Some(&0.0));
    assert_eq!(app.history.undo_len(), start + 1, "a single edit");
    assert_eq!(
        app.ui.mixer.cursor,
        StripId::Return(ret.id),
        "the cursor goes to the new return"
    );
    type_command(&mut app, "return Plate");
    assert_eq!(app.project.mixer.returns[1].name, "Plate");
    type_command(&mut app, "return");
    assert_eq!(app.project.mixer.returns[2].name, "Reverb 2");
    // Sends from both tracks to the first return, one to the second.
    for track in 0..2 {
        app.mixer_select(
            StripId::Track(app.project.tracks[track].id),
            crate::Area::Sends,
        );
        press_keys(&mut app, "a enter");
    }
    app.mixer_select(StripId::Track(app.project.tracks[0].id), crate::Area::Sends);
    press_keys(&mut app, "a enter");
    assert_eq!(sends(&app, 0).len(), 2);
    let before = app.project.clone();
    let steps = app.history.undo_len();

    app.mixer_select(
        StripId::Return(app.project.mixer.returns[0].id),
        crate::Area::Level,
    );
    press(&mut app, "x");
    assert_eq!(app.project.mixer.returns.len(), 2);
    assert_eq!(sends(&app, 0).len(), 1, "the sends to it are gone");
    assert!(sends(&app, 1).is_empty());
    assert_eq!(app.history.undo_len(), steps + 1, "one undo step");
    assert!(app.mixer_strip_ids().contains(&app.ui.mixer.cursor));
    press(&mut app, "u");
    assert_eq!(app.project, before, "sends and return come back in place");
    press(&mut app, "ctrl-r");
    assert_eq!(app.project.mixer.returns.len(), 2);

    // The ninth return is refused.
    press(&mut app, "u");
    for _ in 0..5 {
        press(&mut app, "R");
    }
    assert_eq!(app.project.mixer.returns.len(), 8);
    let steps = app.history.undo_len();
    app.ui.status = None;
    press(&mut app, "R");
    assert_eq!(status(&app), "8 returns is the limit");
    assert_eq!(app.history.undo_len(), steps);
}

#[test]
fn x_on_return_strip_deletes_return() {
    let mut app = mixer_app(1, 2, 8);
    let ids: Vec<_> = app.project.mixer.returns.iter().map(|r| r.id).collect();
    // `x` does nothing on a track's level area or on the master.
    let before = app.project.clone();
    press(&mut app, "x");
    press_keys(&mut app, "l l l l");
    assert_eq!(app.ui.mixer.cursor, StripId::Master);
    press(&mut app, "x");
    assert_eq!(app.project, before);
    press(&mut app, "h");
    press(&mut app, "x");
    assert_eq!(app.project.mixer.returns.len(), 1);
    assert_eq!(app.project.mixer.returns[0].id, ids[0]);
    assert_eq!(
        app.ui.mixer.cursor,
        StripId::Master,
        "the cursor is repaired"
    );
    // `:delreturn` takes the cursor's return; elsewhere the last one.
    press_keys(&mut app, "h");
    assert_eq!(app.ui.mixer.cursor, StripId::Return(ids[0]));
    type_command(&mut app, "delreturn");
    assert!(app.project.mixer.returns.is_empty());
    type_command(&mut app, "delreturn");
    assert_eq!(status(&app), "no return to delete");
    press_keys(&mut app, "u u");
    assert_eq!(app.project.mixer.returns.len(), 2);
}

#[test]
fn send_add_level_pre_post_remove() {
    let mut app = sends_app();
    assert!(app.project.tracks[0].strip.sends.is_empty());
    press(&mut app, "a");
    let picker = app.view().picker.unwrap();
    assert_eq!(
        (picker.title, picker.items),
        ("Send to", vec!["Ret 1".to_owned(), "Ret 2".to_owned()])
    );
    press_keys(&mut app, "j enter");
    assert_eq!(sends(&app, 0), [("Ret 2".to_owned(), -12.0, false)]);
    assert_eq!(app.ui.mixer.send, 0);
    assert_eq!(app.view().mixer.unwrap().strips[0].sends[0].name, "Ret");

    let steps = app.history.undo_len();
    press_keys(&mut app, "L L");
    assert_eq!(sends(&app, 0)[0].1, -10.0);
    assert_eq!(app.history.undo_len(), steps + 1, "a held key is one step");
    press_keys(&mut app, "H");
    assert_eq!(sends(&app, 0)[0].1, -11.0);
    press_keys(&mut app, "shift-up shift-up");
    assert_eq!(sends(&app, 0)[0].1, -10.8);
    press_keys(&mut app, "shift-down");
    assert_eq!(sends(&app, 0)[0].1, -10.9);
    press(&mut app, "0");
    assert_eq!(sends(&app, 0)[0].1, 0.0);
    app.set_now_ms(app.now_ms + 5000);
    press(&mut app, "enter");
    for c in "-6.5".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    assert!(
        app.view()
            .mixer
            .unwrap()
            .detail
            .starts_with("Send (dB)> -6.5")
    );
    press(&mut app, "enter");
    assert_eq!(sends(&app, 0)[0].1, -6.5);
    press(&mut app, "p");
    assert!(sends(&app, 0)[0].2, "now pre-fader");
    assert!(app.view().mixer.unwrap().strips[0].sends[0].pre);
    assert!(app.view().mixer.unwrap().detail.contains("pre"));
    press(&mut app, "p");
    assert!(!sends(&app, 0)[0].2);
    // Down to -inf and back.
    for _ in 0..100 {
        press(&mut app, "H");
    }
    assert_eq!(sends(&app, 0)[0].1, -120.0);
    assert_eq!(
        app.view().mixer.unwrap().strips[0].sends[0].level_text,
        "-inf"
    );

    press(&mut app, "x");
    assert!(sends(&app, 0).is_empty());
    app.ui.status = None;
    for key in ["x", "p", "H", "0", "enter"] {
        press(&mut app, key);
        assert_eq!(status(&app), "no send selected", "{key}");
        app.ui.status = None;
    }
    press(&mut app, "u");
    assert_eq!(sends(&app, 0).len(), 1);
}

#[test]
fn second_send_to_same_return_not_offered() {
    let mut app = sends_app();
    press_keys(&mut app, "a enter");
    assert_eq!(sends(&app, 0)[0].0, "Ret 1");
    press(&mut app, "a");
    assert_eq!(app.view().picker.unwrap().items, ["Ret 2"]);
    press(&mut app, "enter");
    assert_eq!(sends(&app, 0).len(), 2);
    let steps = app.history.undo_len();
    app.ui.status = None;
    press(&mut app, "a");
    assert_eq!(status(&app), "no return to send to");
    assert!(app.ui.picker.is_none());
    assert_eq!(app.history.undo_len(), steps);
    // Another track still has both.
    press(&mut app, "l");
    press(&mut app, "a");
    assert_eq!(app.view().picker.unwrap().items.len(), 2);
    // Returns and the master have no sends area.
    press(&mut app, "esc");
    press_keys(&mut app, "l l l");
    assert_eq!(app.ui.mixer.area, crate::Area::Level);
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, crate::Area::Inserts);
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, crate::Area::Level);
}

#[test]
fn returnname_and_panlaw_commands() {
    let mut app = mixer_app(1, 2, 8);
    press_keys(&mut app, "l");
    let second = app.project.mixer.returns[1].id;
    press(&mut app, "l");
    assert_eq!(app.ui.mixer.cursor, StripId::Return(second));
    app.dirty = false;
    type_command(&mut app, "returnname Big Hall");
    assert_eq!(app.project.mixer.returns[1].name, "Big Hall");
    assert_eq!(app.project.mixer.returns[0].name, "Ret 1");
    assert!(app.dirty);
    assert_eq!(app.view().mixer.unwrap().strips[2].name, "Big Hall");
    press(&mut app, "u");
    assert_eq!(app.project.mixer.returns[1].name, "Ret 2");
    // Off the Mixer it names the last return.
    press(&mut app, "1");
    type_command(&mut app, "returnname Last");
    assert_eq!(app.project.mixer.returns[1].name, "Last");
    // Without a return there is nothing to name.
    let mut empty = mixer_app(1, 0, 8);
    type_command(&mut empty, "returnname X");
    assert_eq!(status(&empty), "no return to rename");

    assert_eq!(app.project.mixer.pan_law, PanLaw::Minus3dB);
    for (arg, law) in [
        ("0", PanLaw::Zero),
        ("-4.5", PanLaw::Minus4_5dB),
        ("-6", PanLaw::Minus6dB),
        ("-3", PanLaw::Minus3dB),
    ] {
        type_command(&mut app, &format!("panlaw {arg}"));
        assert_eq!(app.project.mixer.pan_law, law, "{arg}");
    }
    assert_eq!(status(&app), "Pan law -3 dB");
    press(&mut app, "u");
    assert_eq!(app.project.mixer.pan_law, PanLaw::Minus6dB);
    type_command(&mut app, "panlaw -2");
    assert_eq!(status(&app), "usage: panlaw 0|-3|-4.5|-6");
    assert_eq!(app.project.mixer.pan_law, PanLaw::Minus6dB);
}

#[test]
fn delreturn_removes_channel_sends_in_the_same_step() {
    let mut app = mixer_app(1, 0, 8);
    press(&mut app, "R");
    let send = SendModel {
        to: app.project.mixer.returns[0].id,
        level_db: -12.0,
        pre_fader: false,
    };
    let target = StripId::Channel(app.project.patches[0].id);
    let edit = Edit::AddSend {
        target,
        index: 0,
        send,
    };
    assert!(app.edit("Add send", edit, None));
    let before = app.project.clone();
    type_command(&mut app, "delreturn");
    assert!(app.project.mixer.returns.is_empty(), "{}", status(&app));
    assert!(app.project.channels.is_empty());
    press(&mut app, "u");
    assert_eq!(app.project, before);
}
