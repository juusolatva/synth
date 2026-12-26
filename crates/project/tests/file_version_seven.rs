//! File version 7: the pedal modes of the Drive insert and the Cabinet insert
//! (PLAN.md 7.1). A song is saved as 7 when a Drive of any strip is set above
//! mode 1, by knob or by lane, or any strip has a Cabinet, and as before when
//! not.

mod common;

use common::lanes::lane;
use project::effect_param::{param_descs, param_index};
use project::ids::{PatchId, ReturnId};
use project::model::{EffectKind, InsertModel, Project, ReturnModel, StripModel};
use project::patch::SoundModel;
use project::{PROJECT_VERSION, ProjectError, project_from_ron, project_to_ron};

/// The strips an insert can be on.
#[derive(Debug, Clone, Copy)]
enum On {
    Track,
    Return,
    Channel,
    Master,
}

const STRIPS: [On; 4] = [On::Track, On::Return, On::Channel, On::Master];

/// [`common::base`] with `insert` on one strip.
fn song(on: On, insert: InsertModel) -> Project {
    let mut p = common::base();
    let strip = || StripModel {
        inserts: vec![insert.clone()],
        ..StripModel::default()
    };
    match on {
        On::Track => p.tracks[0].strip.inserts.push(insert),
        On::Return => p.mixer.returns.push(ReturnModel {
            id: ReturnId(90),
            strip: strip(),
            ..ReturnModel::default()
        }),
        On::Channel => {
            p.channels.insert(PatchId(1), strip());
        }
        On::Master => p.mixer.master.inserts.push(insert),
    }
    p
}

fn drive(mode: f32) -> InsertModel {
    InsertModel {
        kind: EffectKind::Drive,
        params: [("mode".to_owned(), mode)].into(),
        ..InsertModel::default()
    }
}

/// A Drive whose knob is at tanh and whose lane moves the mode up to `mode`.
fn drive_with_lane(mode: f32) -> InsertModel {
    let mut insert = drive(0.0);
    let moves = lane(&[(0, 0.0), (960, mode), (1920, 1.0)]);
    insert.automation = [("mode".to_owned(), moves)].into();
    insert
}

/// The version `project` is saved as, after checking that the file loads to
/// the same project and is written the same again.
fn saved_version(project: &Project) -> u32 {
    let text = project_to_ron(project);
    let loaded = project_from_ron(&text).expect("loads");
    assert_eq!(project_to_ron(&loaded), text);
    let after = text.split("version: ").nth(1).expect("a version");
    let digits = after.split(',').next().expect("a comma");
    digits.parse().expect("a number")
}

#[test]
fn a_pedal_mode_on_any_strip_is_version_seven() {
    assert_eq!(PROJECT_VERSION, 7);
    for on in STRIPS {
        for mode in [2.0, 3.0, 4.0] {
            let project = song(on, drive(mode));
            assert_eq!(saved_version(&project), 7, "{on:?} {mode}");
            let loaded = project_from_ron(&project_to_ron(&project)).expect("loads");
            assert_eq!(loaded, project, "{on:?} {mode}");
            let bypassed = InsertModel {
                bypass: true,
                ..drive(mode)
            };
            assert_eq!(saved_version(&song(on, bypassed)), 7, "{on:?} {mode}");
        }
    }
}

#[test]
fn modes_zero_and_one_keep_the_older_version() {
    for on in STRIPS {
        let without = saved_version(&song(on, InsertModel::default()));
        for mode in [0.0, 1.0] {
            let got = saved_version(&song(on, drive(mode)));
            assert_eq!(got, without, "{on:?} {mode}");
        }
    }
    // Only a track's inserts have lanes; a lane makes the file version 4.
    assert_eq!(saved_version(&song(On::Track, drive_with_lane(1.0))), 4);
}

/// The knob stays at tanh: only the lane reaches a pedal, muted or not.
#[test]
fn a_lane_to_a_pedal_mode_is_version_seven() {
    let project = song(On::Track, drive_with_lane(3.0));
    assert_eq!(saved_version(&project), 7);
    let loaded = project_from_ron(&project_to_ron(&project)).expect("loads");
    let points = &loaded.tracks[0].strip.inserts[0].automation["mode"].points;
    assert_eq!(points[1].value, 3.0, "the lane is not clamped");
    let mut muted = project;
    let insert = &mut muted.tracks[0].strip.inserts[0];
    insert.automation.get_mut("mode").expect("the lane").muted = true;
    assert_eq!(saved_version(&muted), 7);
}

fn cabinet() -> InsertModel {
    InsertModel {
        kind: EffectKind::Cabinet,
        ..InsertModel::default()
    }
}

#[test]
fn a_cabinet_on_any_strip_is_version_seven() {
    for on in STRIPS {
        for bypass in [false, true] {
            let insert = InsertModel {
                bypass,
                ..cabinet()
            };
            let project = song(on, insert);
            assert_eq!(saved_version(&project), 7, "{on:?}");
            let loaded = project_from_ron(&project_to_ron(&project)).expect("loads");
            assert_eq!(loaded, project, "{on:?}");
        }
    }
}

/// A Cabinet saved without an `amp` key, as before the amps, has no amp, and
/// one with an amp keeps it in a version 7 file.
#[test]
fn a_cabinet_without_an_amp_key_has_no_amp() {
    let text = project_to_ron(&song(On::Master, cabinet()));
    assert!(!text.contains("\"amp\""), "{text}");
    let loaded = project_from_ron(&text).expect("loads");
    let insert = &loaded.mixer.master.inserts[0];
    assert!(!insert.params.contains_key("amp"));
    let index = param_index(EffectKind::Cabinet, "amp").expect("an amp knob");
    let desc = param_descs(EffectKind::Cabinet)[usize::from(index)];
    assert_eq!(desc.default, 0.0);
    let amped = InsertModel {
        params: [("amp".to_owned(), 3.0)].into(),
        ..cabinet()
    };
    let project = song(On::Master, amped);
    assert_eq!(saved_version(&project), 7);
    let loaded = project_from_ron(&project_to_ron(&project)).expect("loads");
    assert_eq!(loaded, project);
}

/// A patch with another sound model than the synth alone is version 6; with a
/// Cabinet on a channel or the master the song is 7.
#[test]
fn a_ride_song_with_a_cabinet_is_version_seven() {
    for on in [On::Channel, On::Master] {
        let mut project = song(on, cabinet());
        project.patches[0].model = SoundModel::Ride;
        assert_eq!(saved_version(&project), 7, "{on:?}");
    }
}

/// A `mode` of another kind of insert has its own meaning.
#[test]
fn the_mode_of_a_filter_does_not_count() {
    let filter = InsertModel {
        kind: EffectKind::Filter,
        params: [("mode".to_owned(), 3.0)].into(),
        ..InsertModel::default()
    };
    assert_eq!(saved_version(&song(On::Master, filter)), 1);
}

#[test]
fn a_version_above_seven_is_too_new() {
    let text = project_to_ron(&song(On::Master, drive(4.0)));
    let newer = text.replacen("version: 7,", "version: 8,", 1);
    assert!(matches!(
        project_from_ron(&newer),
        Err(ProjectError::TooNew(8))
    ));
}
