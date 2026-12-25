//! The automation example of PLAN 7.2: it parses, holds the lanes it shows and
//! saves as version 4.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam, compile_lane};
use project::dirty::StripParam;
use project::ids::{ReturnId, synth};
use project::patch_param::PatchParamId;
use project::{project_from_ron, project_to_ron};

const PLAN: &str = include_str!("../../../PLAN.md");

/// The second ```ron block of section 7.2.
fn example() -> &'static str {
    let sec = PLAN.split("### 7.2").nth(1).expect("section 7.2");
    let body = sec.split("```ron\n").nth(2).expect("a second ron block");
    body.split("\n```").next().expect("end of block")
}

#[test]
fn the_automation_example_has_its_lanes_and_saves_as_version_4() {
    let p = project_from_ron(example()).expect("parses");
    let track = &p.tracks[0];
    let cutoff = TrackParam::Sound {
        pad: None,
        param: PatchParamId(synth::FILTER_CUTOFF_HZ),
    };
    let targets = [
        LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb)),
        LaneTarget::Track(TrackParam::Send(ReturnId(3))),
        LaneTarget::Track(cutoff),
        LaneTarget::Insert {
            index: 0,
            key: BYPASS_KEY.to_owned(),
        },
    ];
    assert_eq!(track.lane_count(), targets.len());
    for target in &targets {
        let lane = compile_lane(&p, track, target).expect("the lane");
        assert_ne!(lane.id, project::automation::NO_ADDRESS, "{target:?}");
    }
    assert!(track.automation[&cutoff].points[0].hold);
    let saved = project_to_ron(&p);
    assert!(saved.contains("version: 4,"), "{saved}");
    assert_eq!(project_from_ron(&saved).expect("loads"), p);
}
