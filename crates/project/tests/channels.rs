//! Instrument channels (M13b): creation and pruning of entries, what a channel
//! refuses, the references that keep patches and returns, the ops and the file.

mod common;

use common::{add_insert, fails_on, insert, send_to};
use project::dirty::{MixerOp, StripFlag, StripParam};
use project::ids::{MAX_CHANNEL_INSERTS, PatchId, ReturnId, SYNTH_SUB, StripId, TrackId};
use project::model::{
    EffectKind, InstrumentRef, KitSpec, Output, PadSource, PadSpec, Project, SidechainModel,
    StripModel,
};
use project::{Edit, EditError, PROJECT_VERSION, ProjectError, project_from_ron, project_to_ron};

const C1: StripId = StripId::Channel(PatchId(1));
const C2: StripId = StripId::Channel(PatchId(2));
const R7: ReturnId = ReturnId(7);
const T6: TrackId = TrackId(6);

fn fader(target: StripId, value: f32) -> Edit {
    Edit::SetStripParam {
        target,
        param: StripParam::FaderDb,
        value,
    }
}

fn send(target: StripId) -> Edit {
    Edit::AddSend {
        target,
        index: 0,
        send: send_to(R7, -12.0),
    }
}

/// `common::base` plus a kit of two pads, both on patch 2.
fn base() -> Project {
    let mut p = common::base();
    let pad = |note| PadSpec {
        note,
        source: PadSource::Patch(PatchId(2)),
        ..PadSpec::default()
    };
    let kit = KitSpec {
        id: project::ids::KitId(p.alloc_id()),
        name: "Kit".into(),
        pads: vec![pad(36), pad(38)],
    };
    p.apply(Edit::AddKit { kit }).unwrap();
    p
}

fn play(p: &Project, instrument: InstrumentRef) -> Edit {
    let track = p.tracks.iter().find(|t| t.id == T6).unwrap();
    Edit::SetTrackProps {
        id: T6,
        name: track.name.clone(),
        color: track.color,
        instrument,
        armed: track.armed,
    }
}

fn applied(p: &mut Project, edit: Edit) -> (Edit, Vec<MixerOp>) {
    let (inverse, dirty) = p.apply(edit).expect("edit applies");
    (inverse, dirty.mixer_ops)
}

#[test]
fn a_first_write_creates_the_entry_and_the_inverse_prunes_it() {
    let created = MixerOp::ChannelCreated { patch: PatchId(1) };
    let edits = [
        fader(C1, -3.0),
        send(C1),
        add_insert(C1, 0, insert(EffectKind::Reverb)),
        Edit::SetStripFlag {
            target: C1,
            flag: StripFlag::Mute,
            value: true,
        },
    ];
    for edit in edits {
        let mut p = base();
        let before = p.clone();
        let (inverse, ops) = applied(&mut p, edit.clone());
        assert_eq!(ops.len(), 2, "{edit:?}");
        assert_eq!(ops[0], created, "before the value op");
        assert!(p.channels.contains_key(&PatchId(1)));
        assert_ne!(p, before, "equality sees channels");

        let (redo, ops) = applied(&mut p, inverse);
        assert!(!ops.contains(&created), "{edit:?}");
        assert!(p.channels.is_empty(), "{edit:?}");
        assert_eq!(p, before);

        let (_, ops) = applied(&mut p, redo);
        assert_eq!(ops[0], created, "a redo creates it again: {edit:?}");
    }
}

#[test]
fn an_existing_entry_is_not_created_again() {
    let mut p = base();
    applied(&mut p, fader(C1, -3.0));
    let (_, ops) = applied(&mut p, fader(C1, -6.0));
    assert!(matches!(ops[..], [MixerOp::Param { target: C1, .. }]));
    // Undoing the change back to the default creates nothing either.
    let (inverse, _) = applied(&mut p, fader(C1, 0.0));
    assert!(p.channels.is_empty());
    let (_, ops) = applied(&mut p, inverse);
    assert_eq!(ops[0], MixerOp::ChannelCreated { patch: PatchId(1) });
}

#[test]
fn a_write_of_the_default_keeps_no_entry() {
    let mut p = base();
    let (_, ops) = applied(&mut p, fader(C1, 0.0));
    assert!(matches!(ops[..], [MixerOp::Param { .. }]));
    assert!(p.channels.is_empty());
}

#[test]
fn a_channel_takes_four_inserts() {
    let mut p = base();
    for i in 0..MAX_CHANNEL_INSERTS {
        applied(&mut p, add_insert(C1, i, insert(EffectKind::Eq)));
    }
    let e = fails_on(&mut p, add_insert(C1, 0, insert(EffectKind::Eq)));
    assert!(matches!(e, EditError::Invalid(_)), "{e:?}");
}

#[test]
fn refused_edits_change_nothing() {
    let keyed = SidechainModel {
        track: T6,
        ..SidechainModel::default()
    };
    let mut keyed_insert = insert(EffectKind::Compressor);
    keyed_insert.sidechain = Some(keyed);
    let mut p = base();
    let invalid = [
        Edit::SetStripParam {
            target: C1,
            param: StripParam::TrimDb,
            value: 3.0,
        },
        Edit::SetStripFlag {
            target: C1,
            flag: StripFlag::Solo,
            value: true,
        },
        Edit::SetSoloSafe {
            target: C1,
            value: Some(true),
        },
        add_insert(C1, 0, keyed_insert),
        Edit::SetInsertSidechain {
            target: C1,
            index: 0,
            sidechain: Some(keyed),
        },
        send(StripId::Return(R7)),
        send(StripId::Master),
    ];
    for edit in invalid {
        let e = fails_on(&mut p, edit.clone());
        assert!(matches!(e, EditError::Invalid(_)), "{edit:?}: {e:?}");
    }
    // Failures after the entry was made, and on a missing patch.
    let bad = [
        Edit::RemoveInsert {
            target: C1,
            index: 0,
        },
        Edit::RemoveSend {
            target: C1,
            index: 0,
        },
        add_insert(C1, 1, insert(EffectKind::Eq)),
        fader(StripId::Channel(PatchId(99)), -3.0),
    ];
    for edit in bad {
        fails_on(&mut p, edit);
        assert!(p.channels.is_empty());
    }
}

#[test]
fn a_patch_with_a_channel_cannot_be_removed() {
    let mut p = common::base();
    let id = PatchId(p.alloc_id());
    let patch = project::patch::PatchSpec {
        id,
        ..Default::default()
    };
    p.apply(Edit::AddPatch { patch }).unwrap();
    let (inverse, _) = applied(&mut p, fader(StripId::Channel(id), -3.0));
    let e = fails_on(&mut p, Edit::RemovePatch { id });
    assert!(matches!(e, EditError::InUse(_)), "{e:?}");
    applied(&mut p, inverse);
    applied(&mut p, Edit::RemovePatch { id });
}

#[test]
fn a_return_a_channel_sends_to_is_deleted_with_the_send() {
    let mut p = base();
    applied(&mut p, send(C1));
    applied(&mut p, send(C2));
    applied(&mut p, fader(C2, -3.0));
    let e = fails_on(&mut p, Edit::RemoveReturn { id: R7 });
    assert!(matches!(e, EditError::InUse(_)), "{e:?}");
    let mut mixer = p.mixer.clone();
    mixer.returns.clear();
    let e = fails_on(&mut p, Edit::SetMixer { mixer });
    assert!(matches!(e, EditError::Invalid(_)), "{e:?}");

    let before = p.clone();
    let mut edits = p.channel_send_removals(R7);
    assert_eq!(edits.len(), 2);
    edits.push(Edit::RemoveReturn { id: R7 });
    let (inverse, _) = applied(&mut p, Edit::Group(edits));
    assert_eq!(p.channels.keys().copied().collect::<Vec<_>>(), [PatchId(2)]);
    let (_, ops) = applied(&mut p, inverse);
    assert_eq!(p, before);
    assert!(ops.contains(&MixerOp::ChannelCreated { patch: PatchId(1) }));
}

#[test]
fn instrument_changes_and_snapshots_carry_the_channels_of_every_sub() {
    let mut p = base();
    applied(&mut p, send(C2));
    let strip = p.channels[&PatchId(2)].clone();
    let kit = p.drum_kits[0].id;

    let synth = p.strip_snapshot(StripId::Track(T6)).unwrap();
    assert_eq!(synth.channels, [(SYNTH_SUB, strip.clone())]);

    let edit = play(&p, InstrumentRef::DrumKit(kit));
    let (inverse, ops) = applied(&mut p, edit);
    let [
        MixerOp::InstrumentChanged {
            channels,
            return_slots,
            ..
        },
    ] = &ops[..]
    else {
        panic!("{ops:?}");
    };
    assert_eq!(**channels, [(0, strip.clone()), (1, strip.clone())]);
    assert_eq!(return_slots.len(), 1);
    let snap = p.strip_snapshot(StripId::Track(T6)).unwrap();
    assert_eq!(snap.channels, **channels);

    let (_, ops) = applied(&mut p, inverse);
    assert!(matches!(
        &ops[..],
        [MixerOp::InstrumentChanged { channels, .. }] if **channels == [(SYNTH_SUB, strip)]
    ));
}

/// A project with a channel on each patch, all of a channel's fields set.
fn with_channels() -> Project {
    let mut p = base();
    for edit in [
        send(C1),
        add_insert(C1, 0, insert(EffectKind::Delay)),
        fader(C2, -4.5),
        Edit::SetStripParam {
            target: C2,
            param: StripParam::Pan,
            value: 0.25,
        },
    ] {
        applied(&mut p, edit);
    }
    p
}

#[test]
fn version_three_only_with_channels() {
    assert_eq!(PROJECT_VERSION, 10);
    let plain = project_to_ron(&common::base());
    assert!(plain.contains("version: 1,"), "{plain}");
    assert!(!plain.contains("channels"));
    assert!(project_to_ron(&base()).contains("version: 2,"));

    let p = with_channels();
    let text = project_to_ron(&p);
    assert!(text.contains("version: 3,"), "{text}");
    let loaded = project_from_ron(&text).unwrap();
    assert_eq!(loaded, p);
    assert_eq!(project_to_ron(&loaded), text);
}

/// Loads `base()` with `strip` as the channel of `patch`.
fn load_with(patch: PatchId, strip: StripModel) -> Result<Project, ProjectError> {
    let mut p = base();
    p.channels.insert(patch, strip);
    project_from_ron(&project_to_ron(&p))
}

#[test]
fn loading_clamps_prunes_and_refuses_bad_channels() {
    let loud = StripModel {
        fader_db: 99.0,
        ..StripModel::default()
    };
    let loaded = load_with(PatchId(1), loud).unwrap();
    assert_eq!(loaded.channels[&PatchId(1)].fader_db, 6.0);
    let empty = load_with(PatchId(1), StripModel::default()).unwrap();
    assert!(empty.channels.is_empty());

    let set = |f: fn(&mut StripModel)| {
        let mut s = StripModel::default();
        f(&mut s);
        s
    };
    let bad = [
        (99, StripModel::default()),
        (1, set(|s| s.trim_db = 1.0)),
        (1, set(|s| s.output = Output::None)),
        (1, set(|s| s.solo = true)),
        (1, set(|s| s.solo_safe = Some(false))),
        (1, set(|s| s.sends = vec![send_to(ReturnId(99), 0.0)])),
        (1, set(|s| s.sends = vec![send_to(R7, 0.0); 2])),
        (1, set(|s| s.inserts = vec![insert(EffectKind::Eq); 5])),
        (1, set(|s| s.inserts = vec![common::keyed(TrackId(5))])),
    ];
    for (patch, strip) in bad {
        let result = load_with(PatchId(patch), strip.clone());
        assert!(
            matches!(result, Err(ProjectError::Invalid(_))),
            "{strip:?}: {result:?}"
        );
    }
}
