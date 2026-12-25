//! A lane of a synced effect's rate is inert (M17b).

use project::automation::{AutoLane, AutoPoint, drives_a_parameter, rate_is_synced};
use project::model::{EffectKind, InsertModel, StripModel, Track};
use project::{Edit, Project, automation::LaneTarget, ids::StripId, ids::TrackId};

fn lane(values: &[f32]) -> AutoLane {
    AutoLane {
        muted: false,
        points: (0..)
            .zip(values)
            .map(|(tick, &value)| AutoPoint {
                tick,
                value,
                hold: false,
            })
            .collect(),
    }
}

fn chorus(sync: Option<f32>, sync_lane: Option<AutoLane>) -> InsertModel {
    let mut insert = InsertModel {
        kind: EffectKind::Chorus,
        ..InsertModel::default()
    };
    insert.params = sync.map(|v| ("sync".to_owned(), v)).into_iter().collect();
    insert.automation = sync_lane
        .map(|l| ("sync".to_owned(), l))
        .into_iter()
        .collect();
    insert.automation.insert("rate_hz".to_owned(), lane(&[1.0]));
    insert
}

#[test]
fn the_sync_lane_counts_before_the_knob() {
    assert!(!rate_is_synced(&chorus(None, None)));
    assert!(!rate_is_synced(&chorus(Some(0.0), None)));
    assert!(rate_is_synced(&chorus(Some(3.0), None)));
    assert!(rate_is_synced(&chorus(Some(0.0), Some(lane(&[2.0, 4.0])))));
    assert!(!rate_is_synced(&chorus(Some(3.0), Some(lane(&[0.0, 4.0])))));
    let mut muted = lane(&[0.0]);
    muted.muted = true;
    assert!(rate_is_synced(&chorus(Some(3.0), Some(muted))));
    // A kind without a sweep has no synced rate.
    let drive = InsertModel {
        kind: EffectKind::Drive,
        params: [("sync".to_owned(), 3.0)].into(),
        ..InsertModel::default()
    };
    assert!(!rate_is_synced(&drive));
}

#[test]
fn turning_the_sync_knob_recompiles_the_lanes() {
    let id = TrackId(1);
    let mut p = Project::default();
    p.tracks.push(Track {
        id,
        strip: StripModel {
            inserts: vec![chorus(None, None)],
            ..StripModel::default()
        },
        ..Track::default()
    });
    p.recompute_next_id();
    let target = LaneTarget::Insert {
        index: 0,
        key: "rate_hz".to_owned(),
    };
    assert!(drives_a_parameter(&p, &p.tracks[0], &target));
    let (_, dirty) = p
        .apply(Edit::SetInsertParam {
            target: StripId::Track(id),
            index: 0,
            key: "sync".to_owned(),
            value: Some(6.0),
        })
        .expect("applies");
    assert!(dirty.tracks.contains(&id), "{dirty:?}");
    assert!(!drives_a_parameter(&p, &p.tracks[0], &target));
}
