//! The ride as a drum pad and as a synth track play it, against the cymbal on
//! its own.

use dsp::BLOCK;
use dsp::denormal::FtzGuard;
use project::ids::synth as p;
use project::ids::{NO_INSERT, ParamId};
use project::patch::presets;

use super::*;
use crate::instrument::{Instrument, NoteEvent, TimedEvent};
use crate::synth::{DrumKit, PadConfig, SynthInstrument, SynthPatch, compile_patch};

const SR: f32 = 48_000.0;
/// The kit's pads: two rides of one choke group, then a ride of its own.
const RIDE: u8 = 51;
const OTHER: u8 = 52;
const APART: u8 = 53;

type Frames = Vec<[f32; 2]>;
/// What happens at a frame.
type Script<'a> = &'a [(usize, NoteEvent)];

fn ride() -> SynthPatch {
    let spec = presets::factory()
        .into_iter()
        .find(|s| s.name == "Ride")
        .expect("the ride preset");
    compile_patch(&spec)
}

/// A kit of the three ride pads, the first two in one choke group, with the
/// first pad in a buffer of its own.
fn kit() -> DrumKit {
    let pad = |(note, choke)| PadConfig {
        note,
        tune: 60,
        choke,
        patch: ride(),
    };
    DrumKit::new(SR, &[(RIDE, 1), (OTHER, 1), (APART, 0)].map(pad))
}

fn on(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 127 }
}

fn off(pitch: u8) -> NoteEvent {
    NoteEvent::Off { pitch }
}

/// Renders whole blocks up to `frames` with `script`, keeping what `read`
/// takes from each.
fn render_from<I: Instrument>(
    inst: &mut I,
    script: Script,
    frames: usize,
    read: impl Fn(&I, &StereoBuf) -> StereoBuf,
) -> Frames {
    let _ftz = FtzGuard::new();
    let mut out = Frames::new();
    for start in (0..frames).step_by(BLOCK) {
        let events: Vec<TimedEvent> = script
            .iter()
            .filter(|(at, _)| (start..start + BLOCK).contains(at))
            .map(|&(at, event)| TimedEvent {
                frame: (at - start) as u16,
                event,
            })
            .collect();
        let mut buf = StereoBuf::default();
        inst.render(&events, &mut buf);
        let kept = read(inst, &buf);
        out.extend((0..BLOCK).map(|i| [kept.l[i], kept.r[i]]));
    }
    out
}

fn render(inst: &mut impl Instrument, script: Script, frames: usize) -> Frames {
    render_from(inst, script, frames, |_, buf| *buf)
}

/// The first pad alone, out of the kit.
fn first_pad(kit: &mut DrumKit, script: Script, frames: usize) -> Frames {
    kit.set_split(0b1);
    render_from(kit, script, frames, |kit, _| {
        *kit.pad_output(0).expect("the split pad")
    })
}

/// What the cymbal itself plays at the engine's level: `strikes` are frames
/// with a level in dB to hit at, or `None` to clear.
fn cymbal(strikes: &[(usize, Option<f32>)], frames: usize) -> Frames {
    let _ftz = FtzGuard::new();
    let mut ride = Ride::new(SR);
    let mut next = strikes.iter().peekable();
    (0..frames)
        .map(|i| {
            while let Some(&(_, strike)) = next.next_if(|s| s.0 <= i) {
                match strike {
                    Some(level) => ride.hit(level),
                    None => ride.clear(),
                }
            }
            if i % BLOCK == 0 {
                ride.housekeeping();
            }
            let (l, r) = ride.next_frame();
            [LEVEL * l, LEVEL * r]
        })
        .collect()
}

fn peak(x: &[[f32; 2]]) -> f32 {
    x.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
}

/// `got` is `full` under a fade that starts at frame `from` and reaches
/// silence `len` frames later.
fn assert_fades(got: &[[f32; 2]], full: &[[f32; 2]], from: usize, len: usize) {
    assert_eq!(got[..from], full[..from], "before the fade");
    for (i, (g, f)) in got[from..from + len].iter().zip(&full[from..]).enumerate() {
        let gain = 1.0 - i as f32 / len as f32;
        for side in 0..2 {
            let want = f[side] * gain;
            assert!((g[side] - want).abs() < 1e-4, "frame {i}: {g:?} {f:?}");
        }
    }
    assert!(peak(&got[from..from + len / 2]) > 0.0, "not cut at once");
    assert_eq!(peak(&got[from + len + 1..]), 0.0, "silent after it");
}

#[test]
fn a_pad_at_full_velocity_plays_the_cymbal_bit_for_bit() {
    let got = render(
        &mut kit(),
        &[(0, on(RIDE)), (1000, on(RIDE)), (9999, on(RIDE))],
        19_200,
    );
    let want = cymbal(
        &[(0, Some(0.0)), (1000, Some(0.0)), (9999, Some(0.0))],
        19_200,
    );
    assert_eq!(got, want);
}

#[test]
fn a_synth_track_plays_it_at_any_pitch_and_ignores_the_note_off() {
    let mut synth = SynthInstrument::new(SR, ride());
    let script = [
        (0, on(20)),
        (64, off(20)),
        (4800, on(100)),
        (4864, off(100)),
    ];
    let got = render(&mut synth, &script, 9600);
    assert_eq!(got, cymbal(&[(0, Some(0.0)), (4800, Some(0.0))], 9600));
    assert_eq!(synth.active_voices(), 0);
}

#[test]
fn hits_within_5_ms_are_one_hit() {
    let mut synth = SynthInstrument::new(SR, ride());
    let chord = [(0, on(60)), (0, on(64)), (239, on(67))];
    let got = render(&mut synth, &chord, 4800);
    assert_eq!(got, cymbal(&[(0, Some(0.0))], 4800));
    let got = render(
        &mut SynthInstrument::new(SR, ride()),
        &[(0, on(60)), (240, on(60))],
        4800,
    );
    assert_eq!(got, cymbal(&[(0, Some(0.0)), (240, Some(0.0))], 4800));
}

#[test]
fn velocity_sets_the_level_of_the_hit_down_to_40_db() {
    let soft = |vel| {
        let hit = NoteEvent::On { pitch: RIDE, vel };
        render(&mut kit(), &[(0, hit)], 4800)
    };
    let level = 20.0 * (64.0f32 / 127.0).log10();
    assert_eq!(soft(64), cymbal(&[(0, Some(level))], 4800));
    // 1 of 127 would be -42 dB.
    assert_eq!(soft(1), cymbal(&[(0, Some(-40.0))], 4800));
}

#[test]
fn another_pad_of_the_group_chokes_it_in_5_ms_but_it_never_chokes_itself() {
    let full = cymbal(&[(0, Some(0.0))], 9600);
    let got = first_pad(&mut kit(), &[(0, on(RIDE)), (4000, on(OTHER))], 9600);
    assert_fades(&got, &full, 4000, 240);
    let got = first_pad(&mut kit(), &[(0, on(RIDE)), (4000, on(APART))], 9600);
    assert_eq!(got, full, "a pad of no group");
    let got = first_pad(&mut kit(), &[(0, on(RIDE)), (4000, on(RIDE))], 9600);
    assert_eq!(got, cymbal(&[(0, Some(0.0)), (4000, Some(0.0))], 9600));
}

#[test]
fn all_off_fades_it_in_30_ms() {
    let full = cymbal(&[(0, Some(0.0))], 9600);
    let script = [(0, on(RIDE)), (4000, NoteEvent::AllOff)];
    assert_fades(&first_pad(&mut kit(), &script, 9600), &full, 4000, 1440);
    let mut synth = SynthInstrument::new(SR, ride());
    assert_fades(&render(&mut synth, &script, 9600), &full, 4000, 1440);
}

#[test]
fn a_hit_during_a_fade_starts_from_a_cleared_ride() {
    // 100 frames after the last hit, which a clear forgets
    let script = [(0, on(RIDE)), (50, NoteEvent::AllOff), (100, on(RIDE))];
    let got = first_pad(&mut kit(), &script, 9600);
    let want = cymbal(&[(0, Some(0.0)), (100, None), (100, Some(0.0))], 9600);
    assert_eq!(got[100..], want[100..]);
}

#[test]
fn it_is_silent_and_cleared_10_s_after_the_last_hit() {
    let (idle, again) = (480_000, 484_800);
    let got = render(&mut kit(), &[(0, on(RIDE)), (again, on(RIDE))], 489_600);
    let full = cymbal(&[(0, Some(0.0))], idle);
    assert_eq!(got[..idle], full[..]);
    assert!(peak(&full[idle - 4800..]) > 0.0, "still ringing until then");
    assert_eq!(peak(&got[idle..again]), 0.0);
    let want = cymbal(&[(0, Some(0.0)), (idle, None), (again, Some(0.0))], 489_600);
    assert_eq!(got[again..], want[again..]);
}

fn set(index: u16, value: f32) -> NoteEvent {
    let id = ParamId::synth(NO_INSERT, index);
    NoteEvent::Param { id, value }
}

#[test]
fn another_sound_on_its_pad_leaves_it_ringing_under_the_new_trim_and_pan() {
    let mut kit = kit();
    let full = cymbal(&[(0, Some(0.0))], 28_800);
    let played = first_pad(&mut kit, &[(0, on(RIDE))], 9600);
    assert_eq!(played[..], full[..9600]);
    let synth = SynthPatch {
        trim_db: -6.0,
        pan: 1.0,
        ..SynthPatch::sine()
    };
    let changes = [
        (synth, [0.0, 0.501_187], 9600),
        (ride(), [1.0, 1.0], 19_200),
    ];
    for (patch, gains, from) in changes {
        kit.set_pad_patch(0, &patch);
        let got = first_pad(&mut kit, &[], 9600);
        // once the gains have glided over
        for (g, f) in got[4800..].iter().zip(&full[from + 4800..]) {
            for side in 0..2 {
                let want = gains[side] * f[side];
                assert!((g[side] - want).abs() < 1e-4, "{gains:?}: {g:?} {f:?}");
            }
        }
        assert!(peak(&got[4800..]) > 0.0, "it rings on");
    }
}

#[test]
fn a_hit_cuts_the_voices_of_an_earlier_sound() {
    let mut synth = SynthInstrument::new(SR, SynthPatch::sine());
    render(&mut synth, &[(0, on(60))], 4800);
    assert_eq!(synth.active_voices(), 1);
    synth.set_patch(&ride());
    render(&mut synth, &[(0, on(62))], 4800);
    assert_eq!(synth.active_voices(), 0);
}

#[test]
fn a_pad_hit_cuts_the_voices_of_an_earlier_sound() {
    let mut kit = kit();
    kit.set_pad_patch(0, &SynthPatch::sine());
    render(&mut kit, &[(0, on(RIDE))], 4800);
    assert_eq!(kit.active_voices(), 1);
    kit.set_pad_patch(0, &ride());
    render(&mut kit, &[(0, on(RIDE))], 4800);
    assert_eq!(kit.active_voices(), 0);
}

#[test]
fn a_trim_lane_jumps_a_silent_ride_and_glides_a_ringing_one() {
    assert_trim_lane_jumps_and_glides(|| SynthInstrument::new(SR, ride()), on(60));
}

#[test]
fn a_trim_lane_does_the_same_to_a_ride_pad() {
    assert_trim_lane_jumps_and_glides(kit, on(RIDE));
}

/// A trim lane of -20 dB on the ride that `hit` plays: at once while it is
/// silent, gliding while it rings.
fn assert_trim_lane_jumps_and_glides<I: Instrument>(make: impl Fn() -> I, hit: NoteEvent) {
    let full = cymbal(&[(0, Some(0.0))], 9600);
    let quiet = [(p::TRIM_DB, -20.0)];
    let mut silent = make();
    silent.set_lanes(&quiet);
    let got = render(&mut silent, &[(0, hit)], 9600);
    for (g, f) in got.iter().zip(&full) {
        assert!(
            (g[0] - 0.1 * f[0]).abs() < 1e-6,
            "quiet from the first frame"
        );
    }
    let mut ringing = make();
    render(&mut ringing, &[(0, hit)], 4800);
    ringing.set_lanes(&quiet);
    let got = render(&mut ringing, &[], 4800);
    assert!((got[0][0] - full[4800][0]).abs() < 1e-6, "no jump");
    let last = 4799;
    assert!(got[last][0].abs() < 0.15 * full[4800 + last][0].abs());
}

#[test]
fn pan_and_trim_knobs_act_on_it() {
    let mut synth = SynthInstrument::new(SR, ride());
    let script = [(0, set(p::PAN, -1.0)), (4800, on(60))];
    let got = render(&mut synth, &script, 9600);
    let right = got[9000..].iter().fold(0.0f32, |m, f| m.max(f[1].abs()));
    let left = got[9000..].iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
    assert!(left > 0.0 && right < 0.01 * left, "{left} {right}");
}
