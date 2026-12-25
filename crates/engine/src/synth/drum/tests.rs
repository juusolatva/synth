use dsp::BLOCK;
use project::ids::synth as p;
use project::ids::synth::PAD_SHIFT;

use super::*;

mod hits;

const SR: f32 = 48_000.0;

/// A plain sine with a long one-shot amp decay.
fn one_shot() -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.amp_env.sustain = 0.0;
    patch.amp_env.decay_s = 2.0;
    patch.amp_env.release_s = 2.0;
    patch
}

fn silent() -> SynthPatch {
    let mut patch = one_shot();
    patch.oscs[0].level = 0.0;
    patch
}

/// Pads on notes 36, 37, 38, .. in order.
fn kit(pads: &[(u8, SynthPatch)]) -> DrumKit {
    let configs: Vec<PadConfig> = pads
        .iter()
        .zip(36..)
        .map(|(&(choke, patch), note)| PadConfig {
            note,
            tune: 69,
            choke,
            patch,
        })
        .collect();
    DrumKit::new(SR, &configs)
}

fn on(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 127 }
}

fn off(pitch: u8) -> NoteEvent {
    NoteEvent::Off { pitch }
}

fn blocks(seconds: f32) -> usize {
    (seconds * SR / BLOCK as f32).ceil() as usize
}

/// Applies `events` at frame 0 and returns the left channel of `seconds`.
fn run(kit: &mut DrumKit, events: &[NoteEvent], seconds: f32) -> Vec<f32> {
    let timed: Vec<TimedEvent> = events
        .iter()
        .map(|&event| TimedEvent { frame: 0, event })
        .collect();
    let mut left = Vec::new();
    for block in 0..blocks(seconds) {
        let mut out = StereoBuf::SILENT;
        kit.render(if block == 0 { &timed } else { &[] }, &mut out);
        left.extend(out.l);
    }
    left
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn set(pad: u8, index: u16, value: f32) -> NoteEvent {
    NoteEvent::Param {
        id: ParamId::synth(0, p::pad_param(pad, index)),
        value,
    }
}

#[test]
fn an_unmapped_note_is_silent() {
    let mut kit = kit(&[(0, one_shot())]);
    let out = run(&mut kit, &[on(35), on(37), on(200), off(35)], 0.05);
    assert_eq!((peak(&out), kit.active_voices()), (0.0, 0));
}

#[test]
fn a_one_shot_ignores_the_note_off() {
    let mut held = kit(&[(0, one_shot())]);
    let mut let_go = kit(&[(0, one_shot())]);
    let want = run(&mut held, &[on(36)], 0.5);
    let got = run(&mut let_go, &[on(36), off(36)], 0.5);
    assert!(peak(&want) > 0.1);
    assert!(got == want);
}

#[test]
fn a_sustaining_pad_releases_on_note_off() {
    let mut kit = kit(&[(0, SynthPatch::sine())]);
    run(&mut kit, &[on(36)], 0.5);
    assert_eq!(kit.active_voices(), 1);
    run(&mut kit, &[off(36)], 0.2);
    assert_eq!(kit.active_voices(), 0);
}

/// The two ways a sustain reaches a pad that is playing.
const RAISE_SUSTAIN: [fn(&mut DrumKit, SynthPatch); 2] = [
    |kit, patch| {
        let mut raised = patch;
        raised.amp_env.sustain = 0.6;
        kit.set_pad_patch(0, &raised);
    },
    |kit, _| kit.handle(set(0, p::AMP_SUSTAIN, 0.6)),
];

#[test]
fn a_sustain_raised_after_the_note_off_releases_the_one_shot() {
    let mut patch = one_shot();
    patch.amp_env.release_s = 0.1;
    for raise in RAISE_SUSTAIN {
        let mut let_go = kit(&[(0, patch)]);
        run(&mut let_go, &[on(36), off(36)], 0.05);
        raise(&mut let_go, patch);
        run(&mut let_go, &[], 0.5);
        assert_eq!(let_go.active_voices(), 0);
        // Still held: the note-off is yet to come.
        let mut held = kit(&[(0, patch)]);
        run(&mut held, &[on(36)], 0.05);
        raise(&mut held, patch);
        run(&mut held, &[], 0.5);
        assert_eq!(held.active_voices(), 1);
    }
}

#[test]
fn a_choked_voice_keeps_its_fast_release_through_a_sustain_change() {
    for raise in RAISE_SUSTAIN {
        let mut kit = kit(&[(1, one_shot()), (1, silent())]);
        run(&mut kit, &[on(36), off(36)], 0.05);
        run(&mut kit, &[on(37)], 0.001);
        raise(&mut kit, one_shot()); // its release is 2 s
        run(&mut kit, &[], 0.01);
        assert_eq!(kit.active_voices(), 1, "only the choking pad is left");
    }
}

#[test]
fn all_off_kills_every_pad() {
    let mut kit = kit(&[(0, one_shot()), (0, SynthPatch::sine())]);
    run(&mut kit, &[on(36), on(37)], 0.05);
    assert_eq!(kit.active_voices(), 2);
    run(&mut kit, &[NoteEvent::AllOff], 0.04);
    assert_eq!(kit.active_voices(), 0);
}

#[test]
fn a_choke_drops_the_other_pad_below_minus_60_db_within_5_ms() {
    let mut kit = kit(&[(1, one_shot()), (1, silent())]);
    let before = peak(&run(&mut kit, &[on(36)], 0.1));
    let after = run(&mut kit, &[on(37)], 0.05);
    let tail = &after[(0.005 * SR) as usize..];
    assert!(peak(tail) < before / 1000.0, "{} vs {before}", peak(tail));
}

#[test]
fn only_pads_of_one_group_choke_each_other() {
    for (groups, left) in [((0, 0), 2), ((1, 2), 2), ((1, 1), 1)] {
        let mut kit = kit(&[(groups.0, one_shot()), (groups.1, one_shot())]);
        run(&mut kit, &[on(36)], 0.05);
        run(&mut kit, &[on(37)], 0.05);
        assert_eq!(kit.active_voices(), left, "groups {groups:?}");
    }
}

#[test]
fn the_later_of_two_hits_in_one_frame_wins() {
    let mut low = one_shot();
    low.oscs[0].fixed_freq_hz = 100.0;
    let mut both = kit(&[(1, low), (1, one_shot())]);
    let mut high_only = kit(&[(1, low), (1, one_shot())]);
    // The sequencer orders notes of one tick by pitch.
    let got = run(&mut both, &[on(36), on(37)], 0.1);
    let want = run(&mut high_only, &[on(37)], 0.1);
    assert!(got == want);
    assert_eq!(both.active_voices(), 1);
}

#[test]
fn rapid_repeats_use_both_voices_and_end_silent() {
    let mut patch = one_shot();
    patch.amp_env.decay_s = 0.2;
    let mut kit = kit(&[(0, patch)]);
    run(&mut kit, &[on(36)], 0.02);
    run(&mut kit, &[on(36)], 0.001);
    assert_eq!(kit.active_voices(), 2, "the first hit is still fading");
    run(&mut kit, &[], 0.01);
    assert_eq!(kit.active_voices(), 1);
    for _ in 0..5 {
        run(&mut kit, &[on(36)], 0.001);
        assert!(kit.active_voices() <= PAD_VOICES);
    }
    run(&mut kit, &[], 0.5);
    assert_eq!(kit.active_voices(), 0);
}

#[test]
fn pad_changes_touch_only_that_pad() {
    let mut kit = kit(&[(0, one_shot()), (0, one_shot()), (0, one_shot())]);
    kit.handle(set(1, p::NOISE_LEVEL, 0.5));
    let mut replaced = silent();
    replaced.pan = -0.5;
    kit.set_pad_patch(2, &replaced);
    // No such pad, and a parameter of an insert: both ignored.
    kit.handle(set(3, p::NOISE_LEVEL, 0.9));
    kit.set_pad_patch(3, &replaced);
    let insert = ParamId::track_insert(0, 0, p::NOISE_LEVEL);
    kit.set_param(insert, 0.9);

    let mut noisy = one_shot();
    noisy.noise_level = 0.5;
    let got = [0, 1, 2, 3].map(|pad| kit.live_pad_patch(pad));
    assert_eq!(got, [Some(one_shot()), Some(noisy), Some(replaced), None]);
}

/// A held sine whose oscillator has a level decay of `decay_s`.
fn decaying(decay_s: f32) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].env_decay_s = decay_s;
    patch
}

/// Seconds until a hit is 20 dB below its peak.
fn minus_20_db_s(kit: &mut DrumKit) -> f32 {
    let out = run(kit, &[on(36)], 1.0);
    let window = (0.005 * SR) as usize;
    let peaks: Vec<f32> = out.chunks(window).map(peak).collect();
    let top = peak(&peaks);
    let from = peaks.iter().position(|&v| v == top).unwrap_or(0);
    let fallen = peaks[from..].iter().position(|&v| v < top / 10.0);
    (from + fallen.expect("decays")) as f32 * 0.005
}

#[test]
fn a_live_level_decay_change_reaches_idle_and_sounding_pad_voices() {
    let changes: [fn(&mut DrumKit); 2] = [
        |kit| kit.set_pad_patch(0, &decaying(0.5)),
        |kit| kit.handle(set(0, p::osc(0, p::OSC_ENV_DECAY_S), 0.5)),
    ];
    let want = minus_20_db_s(&mut kit(&[(0, decaying(0.5))]));
    assert!((0.15..0.20).contains(&want), "{want}");
    for change in changes {
        let mut idle = kit(&[(0, decaying(0.05))]);
        change(&mut idle);
        assert!((minus_20_db_s(&mut idle) - want).abs() < 0.02);
        let mut sounding = kit(&[(0, decaying(30.0))]);
        run(&mut sounding, &[on(36)], 0.01);
        change(&mut sounding);
        run(&mut sounding, &[], 1.0);
        let level = peak(&run(&mut sounding, &[], 0.1));
        assert!(level < 0.001, "the sounding hit decayed: {level}");
    }
}

#[test]
fn a_choked_voice_keeps_a_release_as_long_as_the_choke_through_a_patch_change() {
    let mut patch = one_shot();
    patch.amp_env.release_s = 0.005; // the choke time
    let mut kit = kit(&[(1, patch), (1, silent())]);
    run(&mut kit, &[on(36)], 0.05);
    run(&mut kit, &[on(37)], 0.001);
    kit.set_pad_patch(0, &one_shot()); // its release is 2 s
    run(&mut kit, &[], 0.01);
    assert_eq!(kit.active_voices(), 1, "only the choking pad is left");
}

#[test]
fn lanes_play_over_their_own_pad() {
    let mut kit = kit(&[(0, one_shot()), (0, one_shot())]);
    let cutoff = (1 << PAD_SHIFT) | p::FILTER_CUTOFF_HZ;
    let knob = one_shot().filter.cutoff_hz;
    kit.set_lanes(&[(cutoff, 300.0)]);
    let played = |kit: &DrumKit| [0, 1].map(|i: usize| kit.pads[i].runtime.patch.filter.cutoff_hz);
    assert_eq!(played(&kit), [knob, 300.0]);
    assert_eq!(
        kit.live_pad_patch(1).map(|p| p.filter.cutoff_hz),
        Some(knob)
    );
    assert_eq!(kit.lane_value(cutoff), Some(300.0));
    assert_eq!(kit.lane_value(p::FILTER_CUTOFF_HZ), None);
    kit.set_pad_patch(1, &one_shot());
    assert_eq!(played(&kit), [knob, 300.0]);
    kit.set_lanes(&[]);
    assert_eq!(played(&kit), [knob, knob]);
}
