//! File version 8 (M17b): a modulation effect on any strip.

use project::ids::{MAX_CHANNEL_INSERTS, PatchId, ReturnId, Slot, TrackId};
use project::model::{EffectKind, InsertModel, ReturnModel, StripModel, Track};
use project::patch::{SoundModel, presets};
use project::{PROJECT_VERSION, Project, ProjectError, project_from_ron, project_to_ron};

const KINDS: [EffectKind; 3] = [EffectKind::Chorus, EffectKind::Phaser, EffectKind::Tremolo];

/// Where the effect goes: a track, a return, the master or a channel.
const STRIPS: [&str; 4] = ["track", "return", "master", "channel"];

fn with_insert(strip: &str, kind: EffectKind) -> Project {
    let insert = InsertModel {
        kind,
        bypass: true,
        params: [("mix".to_owned(), 0.5)].into(),
        ..InsertModel::default()
    };
    let chain = StripModel {
        inserts: vec![insert.clone()],
        ..StripModel::default()
    };
    let mut p = Project::default();
    let patch = PatchId(1);
    p.patches.push(project::patch::PatchSpec {
        id: patch,
        ..presets::factory().remove(0)
    });
    match strip {
        "track" => p.tracks.push(Track {
            id: TrackId(2),
            instrument: project::model::InstrumentRef::Synth(patch),
            strip: chain,
            ..Track::default()
        }),
        "return" => p.mixer.returns.push(ReturnModel {
            id: ReturnId(3),
            name: "R".to_owned(),
            strip: chain,
            slot: Slot(0),
        }),
        "master" => p.mixer.master.inserts.push(insert),
        _ => {
            assert!(chain.inserts.len() <= MAX_CHANNEL_INSERTS);
            p.channels.insert(patch, chain);
        }
    }
    p.recompute_next_id();
    p
}

#[test]
fn a_modulation_effect_anywhere_saves_as_version_8() {
    for kind in KINDS {
        for strip in STRIPS {
            let text = project_to_ron(&with_insert(strip, kind));
            assert!(text.contains("version: 8,"), "{kind:?} on the {strip}");
            let loaded = project_from_ron(&text).expect("loads");
            assert_eq!(project_to_ron(&loaded), text, "{kind:?} on the {strip}");
        }
    }
}

/// Version 8 is checked before 7: a song with a ride that needs both, on a
/// channel and on the master, is 8, and 7 without the modulation effect.
#[test]
fn a_song_that_needs_seven_and_eight_is_version_8() {
    let cabinet = InsertModel {
        kind: EffectKind::Cabinet,
        ..InsertModel::default()
    };
    for kind in KINDS {
        for strip in ["channel", "master"] {
            let mut song = with_insert(strip, kind);
            song.patches[0].model = SoundModel::Ride;
            let inserts = match strip {
                "master" => &mut song.mixer.master.inserts,
                _ => &mut song.channels.get_mut(&PatchId(1)).expect("channel").inserts,
            };
            inserts.push(cabinet.clone());
            let text = project_to_ron(&song);
            assert!(text.contains("version: 8,"), "{kind:?} on the {strip}");
            let loaded = project_from_ron(&text).expect("loads");
            assert_eq!(project_to_ron(&loaded), text, "{kind:?} on the {strip}");
        }
    }
    let mut without = with_insert("master", EffectKind::Drive);
    without.patches[0].model = SoundModel::Ride;
    without.mixer.master.inserts.push(cabinet);
    let text = project_to_ron(&without);
    assert!(text.contains("version: 7,"), "{text}");
}

#[test]
fn other_effects_keep_their_version() {
    let text = project_to_ron(&with_insert("master", EffectKind::Drive));
    assert!(text.contains("version: 1,"), "{text}");
}

#[test]
fn a_newer_version_is_too_new() {
    assert_eq!(PROJECT_VERSION, 10);
    let text = project_to_ron(&with_insert("master", EffectKind::Chorus));
    let newer = text.replace("version: 8,", "version: 11,");
    assert!(matches!(
        project_from_ron(&newer),
        Err(ProjectError::TooNew(11))
    ));
}
