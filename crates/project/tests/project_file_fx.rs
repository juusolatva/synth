//! The PLAN 7.2 example and the golden file with the M12 effects: a Drive and
//! a Delay insert, a key-only track that keys the master compressor, and the
//! save/load round trip with every effect kind and real parameter keys.
//! (`project_file.rs` is near the file-size limit and gets no new tests.)

mod common;

use common::fx::{KEYS, insert_from, keys_of};
use project::ids::{StripId, TrackId};
use project::model::{EffectKind, Output, Project, Tap};
use project::routing::{KeyRoute, MASTER_INDEX, build_routing};
use project::{project_from_ron, project_to_ron};

const PLAN: &str = include_str!("../../../PLAN.md");
const GOLDEN: &str = include_str!("fixtures/example.saved.song.ron");

fn example() -> Project {
    let sec = PLAN.split("### 7.2").nth(1).expect("section 7.2");
    let body = sec.split("```ron\n").nth(1).expect("ron block in 7.2");
    project_from_ron(body.split("\n```").next().expect("end of block")).expect("parses")
}

#[test]
fn example_has_drive_delay_and_a_key_only_track() {
    let p = example();
    let bass = &p.tracks[1].strip.inserts;
    assert_eq!(
        bass.iter().map(|i| i.kind).collect::<Vec<_>>(),
        [EffectKind::Compressor, EffectKind::Drive]
    );
    assert_eq!(bass[1].params["mode"], 1.0);
    let lead = &p.tracks[2].strip.inserts;
    assert_eq!(lead[1].kind, EffectKind::Delay);
    assert_eq!(lead[1].params["time_ms"], 375.0);

    let ghost = &p.tracks[3];
    assert_eq!(ghost.name, "Ghost Kick");
    assert_eq!(ghost.strip.output, Output::None);
    assert!(!ghost.strip.solo);
    let master_comp = &p.mixer.master.inserts[1];
    let key = master_comp
        .sidechain
        .expect("the master compressor is keyed");
    assert_eq!((key.track, key.tap), (ghost.id, Tap::PostFader));
    assert_eq!(p.sidechain_users(ghost.id), [(StripId::Master, 1)]);
    assert_eq!(
        p.sidechain_users(TrackId(1)),
        [(StripId::Track(TrackId(2)), 0)]
    );
}

#[test]
fn example_parameter_keys_are_real_keys() {
    let p = example();
    let inserts = p
        .tracks
        .iter()
        .flat_map(|t| &t.strip.inserts)
        .chain(p.mixer.returns.iter().flat_map(|r| &r.strip.inserts))
        .chain(&p.mixer.master.inserts);
    for insert in inserts {
        let keys = keys_of(insert.kind);
        for (key, value) in &insert.params {
            let (_, lo, hi) = keys
                .iter()
                .find(|(k, ..)| k == key)
                .unwrap_or_else(|| panic!("{:?} has no key {key}", insert.kind));
            assert!(
                (lo..=hi).contains(&value),
                "{key} = {value} is out of range"
            );
        }
    }
}

#[test]
fn example_routing_keys_the_master_from_the_key_only_track() {
    let p = example();
    let table = build_routing(&p).expect("the example routes");
    let ghost = usize::from(p.tracks[3].slot.0);
    assert_eq!(table.outputs[ghost], Output::None);
    let route = table.keys[MASTER_INDEX * project::ids::MAX_INSERTS + 1];
    assert_eq!(
        route,
        Some(KeyRoute {
            src: p.tracks[3].slot.0,
            tap: Tap::PostFader
        })
    );
    assert_ne!(table.tapped_post & (1 << ghost), 0);
}

#[test]
fn golden_file_loads_to_the_example_and_saves_back_identically() {
    let loaded = project_from_ron(GOLDEN).expect("golden loads");
    assert_eq!(loaded, example());
    assert_eq!(project_to_ron(&loaded), GOLDEN);
}

#[test]
fn key_only_output_is_written_and_read_back() {
    let text = project_to_ron(&example());
    assert!(text.contains("output: r#None"), "key-only output is saved");
    let q = project_from_ron(&text).unwrap();
    assert_eq!(q.tracks[3].strip.output, Output::None);
}

#[test]
fn every_kind_with_every_key_round_trips() {
    let mut p = example();
    // Over two tracks: there are more kinds than one strip holds.
    for (track, chunk) in p.tracks.iter_mut().zip(KEYS.chunks(4)) {
        track.strip.inserts.clear();
        for (kind, keys) in chunk {
            let mut insert = insert_from(*kind, track.strip.inserts.len() as u32);
            for (key, lo, hi) in *keys {
                insert.params.insert((*key).to_string(), (lo + hi) * 0.5);
            }
            track.strip.inserts.push(insert);
        }
    }
    let q = project_from_ron(&project_to_ron(&p)).expect("loads");
    assert_eq!(q, p);
    let kinds = q
        .tracks
        .iter()
        .flat_map(|t| &t.strip.inserts)
        .map(|i| i.kind);
    assert!(KEYS.iter().all(|(k, _)| kinds.clone().any(|got| got == *k)));
    assert_eq!(project_to_ron(&q), project_to_ron(&p));
}
