//! The curve of a lane: ranges, the line between points, the cut at a loop
//! end and the compiled address.

mod common;

use common::lanes::*;
use common::*;
use project::Edit;
use project::automation::{
    AutoParam, BYPASS_KEY, Curve, LaneTarget, NO_ADDRESS, TrackParam, compile_lane,
    drives_a_parameter, param_info,
};
use project::compile::{ScoreLane, compile_all};
use project::dirty::StripParam;
use project::effect_param::param_descs;
use project::ids::{ParamId, PatchId, TrackId, insert, strip, synth};
use project::model::{EffectKind, Project};
use project::patch::SoundModel;
use project::patch_param::{PATCH_PARAMS, PatchParamId};
use project::validate::{clamp_fader_db, clamp_pan, clamp_send_db, clamp_trim_db};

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

const ODD: [f32; 8] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    -1.0e30,
    1.0e30,
    -0.0,
    0.0,
    1.4,
];

/// The values of `param` an inverse is checked on.
fn samples(param: &AutoParam) -> Vec<f32> {
    let span = param.max - param.min;
    let mut values: Vec<f32> = (0..=200)
        .map(|i| param.min + span * i as f32 / 200.0)
        .collect();
    values.extend([param.min, param.max, param.default, -60.0, -90.0, -120.0]);
    values.iter().map(|&v| param.clamp(v)).collect()
}

fn check_inverse(what: &str, param: &AutoParam) {
    for v in samples(param) {
        let back = param.from_pos(param.to_pos(v));
        let allowed = 1.0e-3_f32.max(v.abs() * 1.0e-5);
        assert!((back - v).abs() <= allowed, "{what}: {v} -> {back}");
    }
}

#[test]
fn every_automatable_parameter_goes_to_its_axis_and_back() {
    let mut seen = 0;
    for desc in PATCH_PARAMS {
        let target = sound(None, desc.id.0);
        let Some(param) = param_info(&target, None) else {
            let wiring = desc
                .id
                .mod_slot()
                .is_some_and(|(_, f)| f != synth::ModField::Amount);
            assert!(desc.id.0 == synth::VOICES || wiring, "{}", desc.name);
            continue;
        };
        check_inverse(desc.name, &param);
        for v in ODD.into_iter().chain(samples(&param)) {
            let (ours, knob) = (param.clamp(v), desc.clamp(v));
            assert_eq!(ours.to_bits(), knob.to_bits(), "{} {v}", desc.name);
        }
        seen += 1;
    }
    // Not the voice count, nor the `from`, `to` and `via` of each mod slot.
    let fixed = 1 + 3 * usize::from(synth::MOD_SLOTS);
    assert_eq!(seen, PATCH_PARAMS.len() - fixed);
    for kind in KINDS {
        for desc in param_descs(kind) {
            let param = param_info(&of_insert(0, desc.key), Some(kind)).expect(desc.key);
            check_inverse(desc.key, &param);
            for v in ODD.into_iter().chain(samples(&param)) {
                let (ours, knob) = (param.clamp(v), desc.clamp(v));
                assert_eq!(ours.to_bits(), knob.to_bits(), "{kind:?} {} {v}", desc.key);
            }
        }
    }
}

#[test]
fn strip_targets_clamp_like_their_knobs() {
    type Knob = fn(f32) -> f32;
    let strip = |p| LaneTarget::Track(TrackParam::Strip(p));
    let knobs: [(LaneTarget, Knob); 4] = [
        (strip(StripParam::TrimDb), clamp_trim_db),
        (fader(), clamp_fader_db),
        (strip(StripParam::Pan), clamp_pan),
        (send(ReturnId(7)), clamp_send_db),
    ];
    for (target, knob) in knobs {
        let param = param_info(&target, None).expect("automatable");
        check_inverse(&format!("{target:?}"), &param);
        for v in ODD.into_iter().chain(samples(&param)) {
            assert_eq!(
                param.clamp(v).to_bits(),
                knob(v).to_bits(),
                "{target:?} {v}"
            );
        }
    }
}

#[test]
fn some_targets_cannot_be_automated() {
    assert_eq!(param_info(&sound(None, synth::VOICES), None), None);
    assert_eq!(param_info(&sound(Some(36), synth::VOICES), None), None);
    assert_eq!(param_info(&sound(None, 0x7777), None), None);
    assert_eq!(
        param_info(&of_insert(0, "no_such"), Some(EffectKind::Eq)),
        None
    );
    assert_eq!(param_info(&of_insert(0, BYPASS_KEY), None), None);
    let bypass = param_info(&of_insert(0, BYPASS_KEY), Some(EffectKind::Eq));
    assert!(bypass.is_some_and(|p| p.stepped));
}

/// The compiled curve of `points` on `target` of track 5 (with a send to
/// return 7 and a Filter insert).
fn curve(target: LaneTarget, lane: project::automation::AutoLane) -> ScoreLane {
    let mut p = base();
    p.apply(add_insert(T5, 0, common::insert(EffectKind::Filter)))
        .unwrap();
    p.apply(send_edit_on(0, T5, 0, send_to(ReturnId(7), -6.0)))
        .unwrap();
    p.apply(set_lane(TrackId(5), target.clone(), lane)).unwrap();
    compile_lane(&p, &p.tracks[0], &target).expect("compiles")
}

#[test]
fn a_value_is_held_outside_the_points_and_interpolated_between_them() {
    let l = curve(
        LaneTarget::Track(TrackParam::Strip(StripParam::Pan)),
        lane(&[(960, -0.5), (1920, 0.5), (2880, 0.1)]),
    );
    let ticks = [
        -1.0, 0.0, 960.0, 1200.0, 1440.0, 1920.0, 2400.0, 2880.0, 1e18,
    ];
    let values = [-0.5, -0.5, -0.5, -0.25, 0.0, 0.5, 0.3, 0.1, 0.1];
    for (tick, value) in ticks.into_iter().zip(values) {
        assert!((l.value_at(tick) - value).abs() < 1e-6, "{tick}");
    }
    assert_eq!(l.value_at(2880.0).to_bits(), 0.1_f32.to_bits());
    for odd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(l.value_at(odd).is_finite());
    }
}

#[test]
fn a_held_point_and_a_stepped_parameter_do_not_move_in_a_line() {
    let mut held = lane(&[(0, 100.0), (960, 200.0)]);
    held.points[0].hold = true;
    let l = curve(cutoff(), held);
    assert_eq!(l.value_at(959.9), 100.0);
    assert_eq!(l.value_at(960.0), 200.0);

    let mode = curve(of_insert(0, "mode"), lane(&[(0, 0.0), (960, 3.0)]));
    assert_eq!(mode.value_at(959.0), 0.0);
    assert_eq!(mode.value_at(960.0), 3.0);
}

#[test]
fn a_log_midpoint_is_the_geometric_mean() {
    let l = curve(cutoff(), lane(&[(0, 100.0), (1000, 6400.0)]));
    assert!((l.value_at(500.0) - 800.0).abs() < 0.01);
    for (tick, value) in [(0.0, 100.0_f32), (1000.0, 6400.0)] {
        assert_eq!(l.value_at(tick).to_bits(), value.to_bits());
    }
}

#[test]
fn a_fade_to_minus_infinity_reaches_the_bottom_only_at_its_end() {
    let l = curve(fader(), lane(&[(0, 0.0), (6100, -120.0)]));
    assert_eq!(l.value_at(0.0), 0.0);
    // The axis runs from 0 to -61, so one unit is 100 ticks.
    assert!((l.value_at(3000.0) + 30.0).abs() < 1e-4);
    assert!((l.value_at(6000.0) + 60.0).abs() < 1e-4);
    assert!((l.value_at(6050.0) + 90.0).abs() < 1e-2);
    assert!(l.value_at(6099.0) > -120.0);
    assert_eq!(l.value_at(6100.0), -120.0);
}

#[test]
fn a_segment_with_an_end_that_is_off_does_not_interpolate() {
    let target = sound(None, synth::NOISE_ENV_DECAY_S);
    let l = curve(
        target,
        lane(&[(0, 0.0), (960, 1.0), (1920, 4.0), (2880, 0.0)]),
    );
    assert_eq!(l.value_at(900.0), 0.0);
    assert!((l.value_at(1440.0) - 2.0).abs() < 1e-5);
    assert_eq!(l.value_at(2400.0), 4.0);
    assert_eq!(l.value_at(2880.0), 0.0);
}

#[test]
fn glide_is_given_in_the_engine_unit() {
    let l = curve(sound(None, synth::GLIDE_S), lane(&[(0, 250.0)]));
    assert_eq!(l.value_at(0.0), 0.25);
}

/// Checks a cut against the lane it came from.
fn check_cut(lane: &ScoreLane, end: i64) {
    let cut = lane.cut_at(end);
    assert!(!cut.points.is_empty());
    assert!(cut.points.windows(2).all(|w| w[0].tick < w[1].tick));
    assert!(cut.points.iter().all(|p| p.tick <= end));
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-3_f32.max(a.abs() * 1e-5);
    for tick in (0..end).step_by(7) {
        let tick = tick as f64;
        assert!(
            close(cut.value_at(tick), lane.value_at(tick)),
            "{end} {tick}"
        );
    }
    let limit = lane.value_at(end as f64 - 1e-4);
    for tick in [end, end + 1, end + 10_000] {
        let value = cut.value_at(tick as f64);
        assert!(
            (value - limit).abs() < 0.05,
            "{end} {tick}: {value} {limit}"
        );
    }
}

#[test]
fn a_cut_lane_is_the_lane_up_to_the_end_and_constant_after_it() {
    let mut points = lane(&[(960, 100.0), (1920, 400.0), (2880, 1600.0), (3840, 200.0)]);
    points.points[1].hold = true;
    let l = curve(cutoff(), points);
    // Before the first point, at points, inside a line and a held segment.
    for end in [500, 960, 1000, 1920, 2500, 2880, 3000, 3840, 5000] {
        check_cut(&l, end);
    }
    // A hold step exactly at the end stays out of the cut lane.
    assert_eq!(l.cut_at(2880).value_at(2880.0), 400.0);
    assert_eq!(l.cut_at(500).value_at(500.0), 100.0);
}

#[test]
fn addresses_follow_the_slot_the_pad_and_the_insert_position() {
    let mut p = with_kit();
    p.apply(to_kit(&p, 1)).unwrap();
    p.apply(add_insert(T5, 0, common::insert(EffectKind::Eq)))
        .unwrap();
    p.apply(add_insert(T5, 1, automated_filter())).unwrap();
    p.apply(send_edit_on(0, T5, 0, send_to(ReturnId(7), -6.0)))
        .unwrap();
    let (t5, t6) = (p.tracks[0].slot, p.tracks[1].slot);
    let id = |p: &project::model::Project, track: usize, target: LaneTarget| {
        let mut p = p.clone();
        let t = p.tracks[track].id;
        p.apply(set_lane(t, target.clone(), lane(&[(0, 0.5)])))
            .unwrap();
        compile_lane(&p, &p.tracks[track], &target)
            .expect("compiles")
            .id
    };
    assert_eq!(
        id(&p, 0, fader()),
        ParamId::track_strip(t5, strip::FADER_DB)
    );
    assert_eq!(
        id(&p, 0, send(ReturnId(7))),
        ParamId::track_strip(t5, strip::SEND_LEVEL_DB_BASE)
    );
    assert_eq!(
        id(&p, 0, cutoff()),
        ParamId::synth(t5, synth::FILTER_CUTOFF_HZ)
    );
    // Note 38 is the second pad.
    let pad = synth::pad_param(1, synth::FILTER_CUTOFF_HZ);
    assert_eq!(
        id(&p, 1, sound(Some(38), synth::FILTER_CUTOFF_HZ)),
        ParamId::synth(t6, pad)
    );
    assert_eq!(
        id(&p, 0, of_insert(1, "cutoff_hz")),
        ParamId::track_insert(t5, 1, 1)
    );
    assert_eq!(
        id(&p, 0, of_insert(1, BYPASS_KEY)),
        ParamId::track_insert(t5, 1, insert::BYPASS)
    );
    // What the track does not have now.
    for (track, target) in [
        (0, send(ReturnId(99))),
        (1, send(ReturnId(7))),
        (0, sound(Some(36), synth::PAN)),
        (1, sound(None, synth::PAN)),
        (1, sound(Some(99), synth::PAN)),
    ] {
        assert_eq!(id(&p, track, target.clone()), NO_ADDRESS, "{target:?}");
    }
}

/// Lanes that a ride ignores stop driving, and come back with the synth sound.
/// The edit says so, or the engine would keep the old score.
#[test]
fn on_a_ride_only_the_lanes_that_act_on_it_drive() {
    let mut p = base();
    let targets = [synth::FILTER_CUTOFF_HZ, synth::PAN].map(|id| sound(None, id));
    let drives = |p: &Project| {
        targets
            .clone()
            .map(|t| drives_a_parameter(p, &p.tracks[1], &t))
    };
    assert_eq!(drives(&p), [true, true]);
    let mut patch = p.patch(PatchId(2)).unwrap().clone();
    patch.model = SoundModel::Ride;
    let (inverse, dirty) = p.apply(Edit::SetPatch { patch }).unwrap();
    assert_eq!(drives(&p), [false, true]);
    let set = set_lane(TrackId(6), targets[0].clone(), lane(&[(0, 500.0)]));
    p.apply(set).unwrap();
    assert!(dirty.tracks.is_empty(), "no track had a lane");
    let (_, dirty) = p.apply(inverse).unwrap();
    assert_eq!(drives(&p), [true, true]);
    assert!(dirty.tracks.contains(&TrackId(6)));
}

#[test]
fn the_score_has_the_lanes_that_drive_something() {
    let mut p = base();
    let mut muted = lane(&[(0, 0.5)]);
    muted.muted = true;
    let pan = LaneTarget::Track(TrackParam::Strip(StripParam::Pan));
    // Patch 2 has its third oscillator taken away: that lane is inert.
    let mut patch = p.patch(PatchId(2)).unwrap().clone();
    patch.oscs.truncate(1);
    p.apply(Edit::SetPatch { patch }).unwrap();
    let osc3 = sound(None, synth::osc(2, synth::OSC_LEVEL));
    for (target, l) in [
        (pan, muted),
        (send(ReturnId(7)), lane(&[(0, -6.0)])),
        (osc3, lane(&[(0, 0.5)])),
        (fader(), lane(&[(0, -3.0)])),
    ] {
        p.apply(set_lane(TrackId(6), target, l)).unwrap();
    }
    let score = compile_all(&p, 48_000);
    let slot = usize::from(p.tracks[1].slot.0);
    let lanes = &score.tracks[slot].as_ref().unwrap().lanes;
    let ids: Vec<ParamId> = lanes.iter().map(|l| l.id).collect();
    assert_eq!(
        ids,
        [ParamId::track_strip(p.tracks[1].slot, strip::FADER_DB)]
    );
    assert_eq!(score.song_end, 3840);
    let param = PatchParamId(synth::FILTER_CUTOFF_HZ);
    let info = param_info(&sound(None, param.0), None).unwrap();
    assert_eq!(info.curve, Curve::Log);
}
