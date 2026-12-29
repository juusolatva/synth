//! The crash player's rules, mostly on made-up buffers, and the instruments on
//! calculated ones.

use std::sync::LazyLock;

use dsp::BLOCK;
use dsp::denormal::FtzGuard;
use project::ids::synth as p;
use project::patch::SoundModel;

use super::choice::{HARD_MEDIUM, MEDIUM_SOFT};
use super::*;
use crate::crash::{SLOTS, prepare_blocking, slot_of};
use crate::instrument::{Instrument, NoteEvent, TimedEvent};
use crate::synth::voice::Ramp;
use crate::synth::{DrumKit, PadConfig, SynthInstrument, SynthPatch};

const SR: u32 = 48_000;
const NOTE: u8 = 49;
const OTHER: u8 = 50;

/// Calculated once for this test binary.
static BANK: LazyLock<Arc<CrashBank>> = LazyLock::new(|| prepare_blocking(SR));

type Frames = Vec<[f32; 2]>;

/// A private bank whose slot `n` holds `value(n)` for a second.
fn flat_bank(slots: &[usize], value: impl Fn(usize) -> f32) -> Arc<CrashBank> {
    let bank = CrashBank::private(SR);
    for &n in slots {
        bank.put(n, vec![[value(n); 2]; SR as usize]);
    }
    bank
}

/// A crash on buffers that are 1 throughout.
fn ones() -> CrashSound {
    CrashSound::new(flat_bank(&(0..SLOTS).collect::<Vec<_>>(), |_| 1.0))
}

/// The next `frames` frames, in blocks, with no pan and no trim.
fn play(crash: &mut CrashSound, frames: usize) -> Frames {
    let unit = Ramp::new(VOICE_GAIN, VOICE_GAIN);
    let bp = BlockParams {
        out_l: unit,
        out_r: unit,
        ..BlockParams::default()
    };
    let mut out = Frames::new();
    for start in (0..frames).step_by(BLOCK) {
        let n = BLOCK.min(frames - start);
        let mut buf = StereoBuf::default();
        crash.pass(n);
        crash.mix(&bp, &mut buf, 0..n);
        out.extend((0..n).map(|i| [buf.l[i], buf.r[i]]));
    }
    out
}

fn sounding(crash: &CrashSound) -> usize {
    crash
        .voices
        .iter()
        .filter(|v| v.on && !v.is_fading())
        .count()
}

fn fading(crash: &CrashSound) -> usize {
    crash.voices.iter().filter(|v| v.is_fading()).count()
}

/// The voice of the latest hit.
fn newest(crash: &CrashSound) -> &Voice {
    let on = crash.voices.iter().filter(|v| v.on);
    on.min_by_key(|v| v.pos).expect("a voice")
}

/// The slot of the latest hit, played on a cymbal at rest.
fn slot_hit(crash: &mut CrashSound, level: f32) -> [u8; 2] {
    crash.since_hit = u32::MAX;
    crash.voices = [Voice::default(); VOICES];
    crash.hit_level(level);
    newest(crash).sound.slots
}

fn assert_near(got: f32, want: f32) {
    assert!((got - want).abs() < 1e-4, "{got} for {want}");
}

fn db(x: f32) -> f32 {
    dsp::db::db_to_gain(x)
}

#[test]
fn hits_within_5_ms_are_one() {
    let mut crash = ones();
    crash.hit(1.0);
    play(&mut crash, 239);
    crash.hit(1.0);
    assert_eq!(sounding(&crash), 1);
    play(&mut crash, 1);
    crash.hit(1.0);
    assert_eq!(sounding(&crash), 2);
}

#[test]
fn a_hit_on_a_ringing_cymbal_comes_in_lower_and_ducks_the_older() {
    let mut crash = ones();
    crash.hit(1.0);
    play(&mut crash, 4800);
    crash.hit(1.0);
    // 0.1 s after a hard hit
    let stored = (-0.1f32 / 0.7).exp();
    let second = db(-10.0 * (1.0 + 0.5 * stored).log10());
    let ramp = play(&mut crash, 4800);
    assert_near(ramp[0][0], LEVEL * (1.0 + second));
    assert_near(ramp[720][0], LEVEL * (0.92 + second));
    assert_near(ramp[1440][0], LEVEL * (0.84 + second));
    crash.hit(1.0);
    let stored = (stored + 1.0) * (-0.1f32 / 0.7).exp();
    let third = db(-10.0 * (1.0 + 0.5 * stored).log10());
    let out = play(&mut crash, 4800);
    let want = LEVEL * (0.84 * 0.84 + 0.84 * second + third);
    assert_near(out[2000][0], want);
}

#[test]
fn a_ninth_hit_fades_the_oldest() {
    let mut crash = ones();
    for _ in 0..8 {
        crash.hit(1.0);
        play(&mut crash, 480);
    }
    assert_eq!((sounding(&crash), fading(&crash)), (8, 0));
    crash.hit(1.0);
    assert_eq!((sounding(&crash), fading(&crash)), (8, 1));
    let oldest = crash.voices.iter().filter(|v| v.on).max_by_key(|v| v.pos);
    assert!(oldest.is_some_and(Voice::is_fading));
    play(&mut crash, 241);
    assert_eq!((sounding(&crash), fading(&crash)), (8, 0));
}

#[test]
fn with_no_free_voice_the_quietest_fading_one_is_taken() {
    let mut crash = ones();
    for _ in 0..8 {
        crash.hit(1.0);
        play(&mut crash, 480);
    }
    crash.stop();
    assert_eq!((sounding(&crash), fading(&crash)), (0, 8));
    let quietest = |c: &CrashSound| {
        let fading = c.voices.iter().filter(|v| v.is_fading());
        fading.map(Voice::loudness).fold(f32::MAX, f32::min)
    };
    for _ in 0..2 {
        crash.hit(1.0);
        play(&mut crash, 240);
    }
    let before = quietest(&crash);
    crash.hit(1.0);
    assert_eq!((sounding(&crash), fading(&crash)), (3, 7));
    assert!(quietest(&crash) > before);
}

#[test]
fn choke_fades_in_5_ms_stop_in_30_and_a_voice_ends_with_its_buffer() {
    for (cut, frames) in [
        (CrashSound::choke as fn(&mut CrashSound), 240),
        (CrashSound::stop, 1440),
    ] {
        let mut crash = ones();
        crash.hit(1.0);
        play(&mut crash, 4800);
        cut(&mut crash);
        let out = play(&mut crash, 4800);
        assert_near(out[0][0], LEVEL);
        assert_near(out[frames / 2][0], LEVEL / 2.0);
        assert!(out[frames - 2][0] > 0.0 && out[frames + 1][0] == 0.0);
        assert!(!crash.is_ringing());
    }
    let mut crash = ones();
    crash.hit(1.0);
    let out = play(&mut crash, SR as usize + 128);
    assert!(out[SR as usize - 1][0] > 0.0 && out[SR as usize][0] == 0.0);
    assert!(!crash.is_ringing());
}

#[test]
fn choke_keeps_the_counters_and_stop_and_restart_reset_them() {
    let next = |crash: &mut CrashSound| slot_hit(crash, 0.0)[0] / 3;
    let mut crash = ones();
    assert_eq!([(); 4].map(|()| next(&mut crash)), [0, 1, 2, 0]);
    crash.choke();
    assert_eq!(crash.stored, 0.0);
    assert_eq!(next(&mut crash), 1);
    crash.stop();
    assert_eq!(next(&mut crash), 0);
    crash.restart_variations();
    assert_eq!((crash.stored, next(&mut crash)), (0.0, 0));
}

#[test]
fn each_strength_counts_its_own_variations() {
    let mut crash = ones();
    let slots = [0.0, -8.0, -16.0, 0.0, -10.0].map(|l| slot_hit(&mut crash, l)[0]);
    assert_eq!(slots, [0, 1, 2, 3, 4]);
    // Both halves of a crossfade take the counter of the nearest strength.
    assert_eq!(slot_hit(&mut crash, -5.0), [6, 7]);
    assert_eq!(slot_hit(&mut crash, -13.0), [4, 5]);
}

/// The sound a hit at `level` gets with only `ready` slots filled.
fn choice(ready: &[usize], level: f32, variation: usize) -> Option<Sound> {
    let bank = flat_bank(ready, |_| 1.0);
    choose(&bank, level, Variation::new(variation))
}

fn assert_stand_in(sound: Option<Sound>, strength: Strength, variation: usize, level: f32) {
    let sound = sound.expect("a buffer is ready");
    let slot = slot_of(strength, Variation::new(variation)) as u8;
    assert_eq!(sound.slots, [slot; 2]);
    assert_near(sound.gains[0], db(1.1 * (level - strength.level_db())));
    assert_eq!(sound.gains[1], 0.0);
}

#[test]
fn a_missing_buffer_is_stood_in_for_by_the_nearest_ready_one() {
    use Strength::{Hard, Medium, Soft};
    // the same strength in another variation first
    assert_stand_in(choice(&[0, 4, 8], -2.0, 1), Hard, 0, -2.0);
    // then the nearest strength, in the wanted variation if it has it
    assert_stand_in(choice(&[1, 2, 5], -2.0, 0), Medium, 0, -2.0);
    assert_stand_in(choice(&[2, 5], -2.0, 1), Soft, 1, -2.0);
    assert_stand_in(choice(&[0, 2], -9.0, 0), Soft, 0, -9.0);
    // a crossfade takes both from one variation that has both
    let pair = choice(&[0, 3, 4], -5.0, 0).expect("ready");
    assert_eq!(pair.slots, [3, 4]);
    // and without one, the single strength nearest to its level
    assert_stand_in(choice(&[0, 4], -5.0, 0), Medium, 1, -5.0);
    assert_stand_in(choice(&[0, 8], -5.0, 0), Hard, 0, -5.0);
    assert_eq!(choice(&[], 0.0, 0), None);
}

#[test]
fn with_nothing_ready_a_hit_is_silent_and_still_counted() {
    let bank = CrashBank::private(SR);
    let mut crash = CrashSound::new(Arc::clone(&bank));
    crash.hit(1.0);
    assert!(!crash.is_ringing());
    bank.put(3, vec![[1.0; 2]; 100]);
    bank.put(0, vec![[1.0; 2]; 100]);
    assert_eq!(slot_hit(&mut crash, 0.0), [3, 3]);
}

/// Both gains of the sound at `level` with every buffer there, and its slots.
fn full_choice(level: f32) -> Sound {
    choice(&(0..SLOTS).collect::<Vec<_>>(), level, 0).expect("ready")
}

#[test]
fn a_crossfade_meets_the_single_buffer_at_both_edges() {
    for edge in [-4.0, -8.0, -12.0, -16.0] {
        let [above, below] = [1e-4, -1e-4].map(|d| full_choice(edge + d));
        let loud = |s: Sound| {
            let [a, b] = [0, 1].map(|k| (usize::from(s.slots[k]), s.gains[k]));
            let mut gains = [0.0f32; 3];
            gains[a.0] += a.1;
            gains[b.0] += b.1;
            gains
        };
        for (x, y) in loud(above).into_iter().zip(loud(below)) {
            assert!((x - y).abs() < 0.01, "{edge}: {x} and {y}");
        }
    }
}

/// The level of the first second of a hit at `level`, in dB.
fn first_second_db(level: f32, variation: usize) -> f32 {
    let mut crash = CrashSound::new(Arc::clone(&BANK));
    crash.taken = [variation; 3];
    crash.hit_level(level);
    let out = play(&mut crash, SR as usize);
    let power: f32 = out.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum();
    10.0 * (power / (2.0 * SR as f32)).log10()
}

#[test]
fn the_level_falls_with_the_velocity_without_steps() {
    let _ftz = FtzGuard::new();
    for variation in 0..Variation::COUNT {
        let levels: Vec<f32> = (0..=40)
            .map(|k| first_second_db(-(k as f32), variation))
            .collect();
        for (k, pair) in levels.windows(2).enumerate() {
            let step = pair[0] - pair[1];
            assert!(
                step > 0.0 && step <= 2.5,
                "variation {variation}, {k} dB down: a step of {step} dB"
            );
        }
    }
}

#[test]
fn the_pinned_correlations_are_those_of_the_buffers() {
    let sum = |a: &[[f32; 2]], b: &[[f32; 2]]| -> f64 {
        let pairs = a.iter().zip(b).take(SR as usize);
        pairs
            .map(|(x, y)| f64::from(x[0] * y[0] + x[1] * y[1]))
            .sum()
    };
    let pairs = [
        (Strength::Hard, Strength::Medium, HARD_MEDIUM),
        (Strength::Medium, Strength::Soft, MEDIUM_SOFT),
    ];
    for v in Variation::ALL {
        for (upper, lower, pinned) in pairs {
            let [a, b] = [upper, lower].map(|s| BANK.slot(slot_of(s, v)).expect("filled"));
            let c = sum(a, b) / (sum(a, a) * sum(b, b)).sqrt();
            assert!((c - f64::from(pinned)).abs() < 0.07, "{upper:?} {v:?}: {c}");
        }
    }
}

fn patch() -> SynthPatch {
    SynthPatch {
        model: SoundModel::Crash,
        voices: 1,
        vel_sens: 1.0,
        trim_db: 0.0,
        ..SynthPatch::default()
    }
}

/// A kit of two crash pads in one choke group.
fn kit() -> DrumKit {
    assert_eq!(BANK.ready(), SLOTS);
    let pad = |note| PadConfig {
        note,
        tune: 60,
        choke: 1,
        patch: patch(),
    };
    DrumKit::new(SR as f32, &[NOTE, OTHER].map(pad))
}

fn synth() -> SynthInstrument {
    assert_eq!(BANK.ready(), SLOTS);
    SynthInstrument::new(SR as f32, patch())
}

fn on(vel: u8) -> NoteEvent {
    NoteEvent::On { pitch: NOTE, vel }
}

/// Whole blocks up to `frames`, the events at frame 0 first.
fn render(inst: &mut impl Instrument, first: &[NoteEvent], frames: usize) -> Frames {
    let _ftz = FtzGuard::new();
    let mut events: Vec<TimedEvent> = first
        .iter()
        .map(|&event| TimedEvent { frame: 0, event })
        .collect();
    let mut out = Frames::new();
    for _ in 0..frames.div_ceil(BLOCK) {
        let mut buf = StereoBuf::default();
        inst.render(&events, &mut buf);
        events.clear();
        out.extend((0..BLOCK).map(|i| [buf.l[i], buf.r[i]]));
    }
    out
}

/// What an idle `inst` plays for `vel` is the hard buffer, times the gain of
/// its level and of the player.
fn assert_is_the_buffer(inst: &mut impl Instrument, vel: u8) {
    let gain = LEVEL * db(0.8 * 20.0 * (f32::from(vel) / 127.0).log10());
    let buffer = BANK.slot(0).expect("filled");
    let out = render(inst, &[on(vel)], buffer.len() + BLOCK);
    for (i, (got, want)) in out.iter().zip(buffer).enumerate() {
        for side in 0..2 {
            let off = (got[side] - gain * want[side]).abs();
            assert!(off < 1e-6, "velocity {vel}, frame {i}: off by {off}");
        }
    }
    assert!(out[buffer.len()..].iter().all(|f| *f == [0.0; 2]));
}

#[test]
fn a_synth_and_a_pad_play_the_buffer_times_its_gain() {
    for vel in [127, 100] {
        assert_is_the_buffer(&mut synth(), vel);
        assert_is_the_buffer(&mut kit(), vel);
    }
}

/// A hard hit 0.1 s after another adds to it: the first ducks to 0.84 over
/// 30 ms, and the second takes the next variation at its lower gain.
fn assert_second_hit_rings(inst: &mut impl Instrument) {
    render(inst, &[on(127)], 4800);
    let got = render(inst, &[on(127)], 4800);
    let [first, second] = [0, 1].map(|v| {
        let slot = slot_of(Strength::Hard, Variation::new(v));
        BANK.slot(slot).expect("filled")
    });
    let room = db(-10.0 * (1.0 + 0.5 * (-0.1f32 / 0.7).exp()).log10());
    for (i, frame) in got.iter().enumerate() {
        let duck = (1.0 - 0.16 * i as f32 / 1440.0).max(0.84);
        for side in 0..2 {
            let want = LEVEL * (duck * first[4800 + i][side] + room * second[i][side]);
            let off = (frame[side] - want).abs();
            assert!(off < 1e-4, "frame {i}: off by {off}");
        }
    }
}

#[test]
fn a_second_hit_on_a_synth_and_on_a_pad_rings_over_the_first() {
    assert_second_hit_rings(&mut synth());
    assert_second_hit_rings(&mut kit());
}

/// Panic fades a ringing crash out in 30 ms.
fn assert_all_off_silences(inst: &mut impl Instrument) {
    render(inst, &[on(127)], 4800);
    let got = render(inst, &[NoteEvent::AllOff], 4800);
    assert!(got[..1440].iter().any(|f| f[0] != 0.0), "a fade, not a cut");
    assert!(got[1441..].iter().all(|f| *f == [0.0; 2]), "still ringing");
}

#[test]
fn all_off_silences_a_crash_on_a_synth_and_on_a_pad() {
    assert_all_off_silences(&mut synth());
    assert_all_off_silences(&mut kit());
}

#[test]
fn a_hard_hit_is_at_the_level_of_the_mix() {
    let out = render(&mut synth(), &[on(127)], 67_200);
    let power: f32 = out.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum();
    let level = 10.0 * (power / (2.0 * out.len() as f32)).log10();
    assert!((level + 28.0).abs() < 0.1, "{level} dBFS");
}

#[test]
fn pan_and_trim_act_on_it_and_pitch_and_note_off_do_not() {
    let full = render(&mut synth(), &[on(127)], 4800);
    let off = NoteEvent::Off { pitch: NOTE };
    let low = NoteEvent::On {
        pitch: 30,
        vel: 127,
    };
    assert_eq!(render(&mut synth(), &[low, off], 4800), full);
    let mut quiet = synth();
    quiet.set_patch(&SynthPatch {
        pan: -1.0,
        trim_db: -20.0,
        ..patch()
    });
    // past the smoothing
    render(&mut quiet, &[], 9600);
    let got = render(&mut quiet, &[on(127)], 4800);
    for (g, f) in got.iter().zip(&full) {
        assert!((g[0] - 0.1 * f[0]).abs() < 1e-5 && g[1].abs() < 1e-5);
    }
}

#[test]
fn a_pad_of_the_choke_group_cuts_it_off() {
    let mut kit = kit();
    render(&mut kit, &[on(127)], 4800);
    let other = NoteEvent::On {
        pitch: OTHER,
        vel: 1,
    };
    let got = render(&mut kit, &[other], 4800);
    // what is left after 5 ms is the soft hit of the other pad
    let soft = render(&mut self::kit(), &[other], 4800);
    assert!(
        soft.iter().skip(256).any(|f| f[0].abs() > 1e-3),
        "it sounds"
    );
    for (g, s) in got.iter().zip(&soft).skip(256) {
        assert!((g[0] - s[0]).abs() < 1e-6);
    }
}

/// Plays a synth sound, swaps to the crash and back, with `swap`.
fn assert_live_swaps<I: Instrument>(inst: &mut I, swap: impl Fn(&mut I, &SynthPatch)) {
    let tone = SynthPatch {
        vel_sens: 1.0,
        ..SynthPatch::default()
    };
    swap(inst, &tone);
    render(inst, &[on(127)], 4800);
    swap(inst, &patch());
    let got = render(inst, &[on(127)], 4800);
    // the synth voice is gone and the crash plays as on an idle instrument
    let alone = render(&mut synth(), &[on(127)], 4800);
    let off = |f: usize| (got[f][0] - alone[f][0]).abs();
    assert!(off(4000) < 1e-4, "{}", off(4000));
    swap(inst, &tone);
    let after = render(inst, &[], 9600);
    assert!(after[9000..].iter().any(|f| f[0] != 0.0), "it rings on");
}

#[test]
fn a_live_swap_to_and_from_the_crash() {
    assert_live_swaps(&mut synth(), |s, patch| s.set_patch(patch));
    assert_live_swaps(&mut kit(), |k, patch| k.set_pad_patch(0, patch));
}

/// A trim lane of -20 dB on the synth, or on the first pad of the kit.
fn assert_trim_lane_jumps_then_glides<I: Instrument>(make: fn() -> I) {
    let quiet = [(p::TRIM_DB, -20.0)];
    let full = render(&mut make(), &[on(127)], 9600);
    let mut silent = make();
    silent.set_lanes(&quiet);
    let got = render(&mut silent, &[on(127)], 9600);
    for (g, f) in got.iter().zip(&full) {
        assert!((g[0] - 0.1 * f[0]).abs() < 1e-6, "from the first frame");
    }
    let mut ringing = make();
    render(&mut ringing, &[on(127)], 4800);
    ringing.set_lanes(&quiet);
    let got = render(&mut ringing, &[], 4800);
    assert!((got[0][0] - full[4800][0]).abs() < 1e-6, "no jump");
    assert!(got[4799][0].abs() < 0.15 * full[9599][0].abs());
}

#[test]
fn a_trim_lane_jumps_a_silent_crash_and_glides_a_ringing_one() {
    assert_trim_lane_jumps_then_glides(synth);
    assert_trim_lane_jumps_then_glides(kit);
}
