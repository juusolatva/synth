//! The insert, send and picker logic on a channel, which no screen's cursor
//! reaches yet: it must not take the strip for a track or the master.

use project::dirty::StripFlag;
use project::ids::{MAX_CHANNEL_INSERTS, MAX_INSERTS, PatchId, ReturnId, StripId};

use super::*;
use crate::chain::{insert_cap, takes_sends};

/// An app with one return and the channel strip of its first track's patch.
fn channel_app() -> (App, StripId, ReturnId) {
    let mut app = App::new();
    app.new_return(None);
    let patch: PatchId = app.project.patches[0].id;
    let ret = app.project.mixer.returns[0].id;
    (app, StripId::Channel(patch), ret)
}

#[test]
fn channels_take_sends_and_fewer_inserts() {
    let channel = StripId::Channel(PatchId(1));
    assert!(takes_sends(channel));
    assert!(!takes_sends(StripId::Master));
    assert_eq!(insert_cap(channel), MAX_CHANNEL_INSERTS);
    assert_eq!(insert_cap(StripId::Master), MAX_INSERTS);
}

#[test]
fn a_picked_and_typed_send_reaches_a_channel() {
    let (mut app, channel, ret) = channel_app();
    app.mixer_send_picked(channel, 0);
    app.send_entry_commit(channel, ret, "-6");
    let sends = app.strip_sends(channel);
    assert_eq!(sends.len(), 1);
    assert_eq!((sends[0].to, sends[0].level_db), (ret, -6.0));
}

#[test]
fn a_picked_insert_reaches_a_channel_which_offers_no_key() {
    let (mut app, channel, _) = channel_app();
    app.mixer_insert_picked(channel, 2);
    assert_eq!(app.insert_count(channel), 1);
    assert!(app.sidechain_choices(channel).is_empty());
}

#[test]
fn an_untouched_channel_is_flat_and_centred() {
    let (mut app, channel, _) = channel_app();
    app.project.mixer.master.fader_db = -3.0;
    assert_eq!(app.strip_fader_db(channel), 0.0);
    app.mixer_set_pan(channel, 0.5, false);
    assert_eq!(app.strip_model(channel).map(|s| s.pan), Some(0.5));
}

#[test]
fn a_channel_has_mute_but_no_solo() {
    let (mut app, channel, _) = channel_app();
    assert!(app.flag_refusal(channel, StripFlag::Solo, true).is_some());
    assert_eq!(app.mixer_toggle_flag(channel, StripFlag::Mute), Some(true));
}
