use dsp::adsr::Stage;
use dsp::osc::Waveform;
use project::ids::synth as p;

use super::voice::PANIC_RELEASE_S;
use super::*;

mod matrix;
mod percussion;
mod string;
mod unison;

const SR: f32 = 48_000.0;

fn synth(patch: SynthPatch) -> SynthInstrument {
    SynthInstrument::new(SR, patch)
}

fn on(pitch: u8, vel: u8) -> TimedEvent {
    TimedEvent {
        frame: 0,
        event: NoteEvent::On { pitch, vel },
    }
}

fn off(pitch: u8) -> TimedEvent {
    TimedEvent {
        frame: 0,
        event: NoteEvent::Off { pitch },
    }
}

fn param(param: u16, value: f32) -> TimedEvent {
    TimedEvent {
        frame: 0,
        event: NoteEvent::Param {
            id: ParamId::synth(0, param),
            value,
        },
    }
}

/// Renders `blocks` blocks, applying `events` in the first one. Returns (left, right).
fn run(s: &mut SynthInstrument, events: &[TimedEvent], blocks: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for b in 0..blocks {
        let mut buf = StereoBuf::SILENT;
        s.render(if b == 0 { events } else { &[] }, &mut buf);
        l.extend_from_slice(&buf.l);
        r.extend_from_slice(&buf.r);
    }
    (l, r)
}

fn blocks(seconds: f32) -> usize {
    (seconds * SR / BLOCK as f32).ceil() as usize
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

fn rising_crossings(x: &[f32]) -> usize {
    x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
}

fn sounding_notes(s: &SynthInstrument) -> Vec<u8> {
    let mut v: Vec<u8> = s
        .voices
        .iter()
        .filter(|v| v.gate())
        .map(Voice::note)
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn a_note_plays_at_the_right_pitch_and_level() {
    for (note, hz) in [(69u8, 440.0f32), (57, 220.0), (81, 880.0), (60, 261.6256)] {
        let mut s = synth(SynthPatch::sine());
        let (l, r) = run(&mut s, &[on(note, 127)], blocks(1.1));
        let tail = &l[(0.1 * SR) as usize..(1.1 * SR) as usize];
        let got = rising_crossings(tail);
        assert!(
            got.abs_diff(hz.round() as usize) <= 1,
            "note {note}: {got} cycles in 1 s, want {hz}"
        );
        assert!(
            (peak(tail) - VOICE_GAIN).abs() < 0.005,
            "level {}",
            peak(tail)
        );
        assert_eq!(l, r, "centred");
    }
}

#[test]
fn detune_shifts_each_oscillator() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].semis = 12.0;
    patch.oscs[0].cents = -100.0; // net +11 semitones
    let mut s = synth(patch);
    run(&mut s, &[on(69, 127)], 1);
    let want = dsp::pitch::midi_to_hz(80.0);
    assert!(
        (s.voices[0].osc_freq(0) - want).abs() < 0.01,
        "{} vs {want}",
        s.voices[0].osc_freq(0)
    );
    let (l, _) = run(&mut s, &[], blocks(1.0));
    assert!(rising_crossings(&l).abs_diff(want.round() as usize) <= 1);
}

#[test]
fn chords_use_one_voice_per_note_and_retriggers_reuse_it() {
    let mut s = synth(SynthPatch::default());
    run(&mut s, &[on(60, 100), on(64, 100), on(67, 100)], 4);
    assert_eq!(sounding_notes(&s), vec![60, 64, 67]);
    assert_eq!(s.active_voices(), 3);
    run(&mut s, &[on(64, 80)], 4);
    assert_eq!(s.active_voices(), 3, "same note reuses its voice");
    run(&mut s, &[off(64)], 1);
    assert_eq!(sounding_notes(&s), vec![60, 67]);
    run(&mut s, &[on(64, 80)], 1);
    assert_eq!(
        s.active_voices(),
        3,
        "a releasing note is retriggered in place"
    );
    run(&mut s, &[off(99)], 1); // never played: harmless
    assert_eq!(sounding_notes(&s), vec![60, 64, 67]);
}

#[test]
fn stealing_takes_the_quietest_releasing_voice_first() {
    let mut patch = SynthPatch::sine();
    patch.voices = 4;
    patch.amp_env.release_s = 2.0;
    let mut s = synth(patch);
    run(
        &mut s,
        &[on(60, 100), on(62, 100), on(64, 100), on(65, 100)],
        10,
    );
    // 64 (the higher voice slot) is released first, so it is quieter than 62
    // by the time 67 arrives: "first releasing voice" would pick 62.
    run(&mut s, &[off(64)], 200);
    run(&mut s, &[off(62)], 20);
    run(&mut s, &[on(67, 100)], 1);
    assert_eq!(s.active_voices(), 4, "the pool is capped at 4");
    let notes: Vec<u8> = s.voices[..4].iter().map(Voice::note).collect();
    assert!(
        !notes.contains(&64) && notes.contains(&62),
        "stole 64 (quieter), kept 62: {notes:?}"
    );
}

#[test]
fn stealing_takes_the_oldest_held_voice_when_none_is_releasing() {
    let mut patch = SynthPatch::sine();
    patch.voices = 3;
    let mut s = synth(patch);
    for n in [60u8, 62, 64] {
        run(&mut s, &[on(n, 100)], 2);
    }
    run(&mut s, &[on(60, 100)], 2); // re-press: 60 is now the newest
    run(&mut s, &[on(67, 100)], 1);
    assert_eq!(sounding_notes(&s), vec![60, 64, 67], "62 was the oldest");
    run(&mut s, &[on(69, 100)], 1);
    assert_eq!(sounding_notes(&s), vec![60, 67, 69]);
    assert_eq!(
        s.voices[3..].iter().filter(|v| !v.is_idle()).count(),
        0,
        "never beyond the limit"
    );
}

/// Upper bound of the per-sample step of `n` sines at `peak` each, plus the
/// envelope's contribution. A click is a step far above this.
fn smooth_bound(notes: &[u8], peak_each: f32) -> f32 {
    let slope: f32 = notes
        .iter()
        .map(|&n| std::f32::consts::TAU * dsp::pitch::midi_to_hz(f32::from(n)) / SR * peak_each)
        .sum();
    // Fastest legitimate envelope move: the start of the 10 ms attack.
    let env = 1.2 * (1.0 - (-(6.0f32.ln()) / (0.01 * SR)).exp()) * peak_each * notes.len() as f32;
    slope + env
}

#[test]
fn chords_steals_and_releases_do_not_click() {
    let mut patch = SynthPatch::sine();
    patch.voices = 3;
    let mut s = synth(patch);
    let mut all = Vec::new();
    let mut step = |s: &mut SynthInstrument, events: &[TimedEvent], n: usize| {
        all.extend(run(s, events, n).0);
    };
    step(&mut s, &[on(60, 127), on(64, 127), on(67, 127)], 37);
    step(&mut s, &[on(72, 127)], 23); // steals 60
    step(&mut s, &[on(74, 127), on(76, 100)], 41); // steals two
    step(&mut s, &[off(74), off(72)], 13);
    step(&mut s, &[on(72, 64)], 29); // retrigger a releasing note at a new velocity
    step(
        &mut s,
        &[TimedEvent {
            frame: 0,
            event: NoteEvent::AllOff,
        }],
        200,
    );
    let bound = smooth_bound(&[72, 74, 76], VOICE_GAIN);
    assert!(
        max_step(&all) < bound,
        "max step {} vs {bound}",
        max_step(&all)
    );
    assert!(all[all.len() - 1000..].iter().all(|&x| x == 0.0));
}

#[test]
fn velocity_sensitivity() {
    let mut patch = SynthPatch::sine();
    patch.vel_sens = 1.0;
    let mut s = synth(patch);
    let (l, _) = run(&mut s, &[on(69, 127)], blocks(0.2));
    let full = peak(&l[l.len() / 2..]);
    let mut s = synth(patch);
    let (l, _) = run(&mut s, &[on(69, 64)], blocks(0.2));
    let half = peak(&l[l.len() / 2..]);
    assert!((half / full - 64.0 / 127.0).abs() < 0.01, "{half} / {full}");
    patch.vel_sens = 0.0;
    let mut s = synth(patch);
    let (l, _) = run(&mut s, &[on(69, 1)], blocks(0.2));
    assert!(
        (peak(&l[l.len() / 2..]) - full).abs() < 1e-3,
        "no sensitivity: full level"
    );
}

#[test]
fn zero_velocity_is_note_off() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[on(60, 100)], 4);
    run(&mut s, &[on(60, 0)], 1);
    assert!(sounding_notes(&s).is_empty());
}

#[test]
fn events_take_effect_at_their_frame() {
    let mut s = synth(SynthPatch::sine());
    let mut buf = StereoBuf::SILENT;
    s.render(
        &[TimedEvent {
            frame: 32,
            event: NoteEvent::On {
                pitch: 69,
                vel: 127,
            },
        }],
        &mut buf,
    );
    assert!(
        buf.l[..33].iter().all(|&x| x == 0.0),
        "silent until frame 32 (sin(0) = 0)"
    );
    assert!(buf.l[33] > 0.0);

    // Frames past the block end are clamped to the end.
    let mut s = synth(SynthPatch::sine());
    let mut buf = StereoBuf::SILENT;
    s.render(
        &[TimedEvent {
            frame: 999,
            event: NoteEvent::On {
                pitch: 69,
                vel: 127,
            },
        }],
        &mut buf,
    );
    assert!(buf.l.iter().all(|&x| x == 0.0));
    assert_eq!(s.active_voices(), 1);
}

#[test]
fn render_adds_into_the_buffer() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[on(69, 127)], 20);
    let mut a = StereoBuf::SILENT;
    let mut probe = synth(SynthPatch::sine());
    run(&mut probe, &[on(69, 127)], 20);
    probe.render(&[], &mut a);
    let mut b = StereoBuf {
        l: [0.5; BLOCK],
        r: [0.5; BLOCK],
    };
    s.render(&[], &mut b);
    for i in 0..BLOCK {
        assert!((b.l[i] - (a.l[i] + 0.5)).abs() < 1e-6);
    }
}

#[test]
fn all_notes_off_fades_out_quickly() {
    let mut patch = SynthPatch::sine();
    patch.amp_env.release_s = 10.0;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 127), on(67, 127)], 20);
    let (l, _) = run(
        &mut s,
        &[TimedEvent {
            frame: 0,
            event: NoteEvent::AllOff,
        }],
        blocks(PANIC_RELEASE_S) + 1,
    );
    assert_eq!(s.active_voices(), 0, "done within the panic release time");
    assert_eq!(*l.last().unwrap(), 0.0);
}

#[test]
fn sustain_zero_frees_the_voice_after_the_decay() {
    let mut patch = SynthPatch::sine();
    patch.amp_env.sustain = 0.0;
    patch.amp_env.decay_s = 0.05;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 127)], blocks(0.1));
    assert_eq!(s.active_voices(), 0);
    run(&mut s, &[off(60)], 1); // late note-off is harmless
    assert_eq!(s.active_voices(), 0);
}

#[test]
fn mono_last_note_priority_with_retrigger() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.amp_env.sustain = 0.5; // so a retriggered attack is visibly in progress
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.1));
    assert_eq!(s.voices[0].stage(), Stage::Sustain);
    run(&mut s, &[on(64, 100)], 1);
    assert_eq!(
        (s.voices[0].note(), s.voices[0].stage()),
        (64, Stage::Attack),
        "not legato: retrigger"
    );
    run(&mut s, &[on(67, 100)], blocks(0.1));
    run(&mut s, &[off(64)], 1); // a key under the sounding one
    assert_eq!(s.voices[0].note(), 67);
    assert_eq!(s.voices[0].stage(), Stage::Sustain);
    run(&mut s, &[off(67)], 1);
    assert_eq!(
        (s.voices[0].note(), s.voices[0].stage()),
        (60, Stage::Attack),
        "back to the held 60"
    );
    assert_eq!(s.voices[0].pitch(), 60.0, "no glide: jumps");
    run(&mut s, &[off(60)], 1);
    assert_eq!(s.voices[0].stage(), Stage::Release);
    assert_eq!(s.active_voices(), 1, "only ever one voice");
}

#[test]
fn mono_legato_glides_without_retrigger() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.legato = true;
    patch.glide_s = 0.05;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], 40);
    assert_eq!(s.voices[0].pitch(), 60.0, "first note does not glide");
    run(&mut s, &[on(72, 100)], 1);
    let v = &s.voices[0];
    assert_eq!(v.stage(), Stage::Sustain, "legato: no retrigger");
    assert_eq!(v.pitch_target(), 72.0);
    assert!(
        v.pitch() > 60.0 && v.pitch() < 61.0,
        "gliding: {}",
        v.pitch()
    );
    // One time constant later: 63% of the way.
    run(&mut s, &[], blocks(0.05) - 1);
    let p = s.voices[0].pitch();
    assert!((p - (60.0 + 12.0 * 0.632)).abs() < 0.3, "{p}");
    run(&mut s, &[], blocks(0.5));
    assert_eq!(s.voices[0].pitch(), 72.0);
    // Release the top note: glide back down to the held 60, still no retrigger.
    run(&mut s, &[off(72)], 1);
    assert_eq!(
        (s.voices[0].pitch_target(), s.voices[0].stage()),
        (60.0, Stage::Sustain)
    );
    // A new note after all keys are up starts fresh: no glide.
    run(&mut s, &[off(60)], blocks(0.2));
    run(&mut s, &[on(48, 100)], 1);
    assert_eq!(s.voices[0].pitch(), 48.0);
}

#[test]
fn mono_glide_audibly_sweeps_the_frequency() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.legato = true;
    patch.glide_s = 0.1;
    let mut s = synth(patch);
    run(&mut s, &[on(57, 127)], blocks(0.2));
    run(&mut s, &[on(69, 127)], 1);
    let (l, _) = run(&mut s, &[], blocks(1.0));
    let first = rising_crossings(&l[..4800]); // 0.1 s: between 220 and 440 Hz
    let last = rising_crossings(&l[l.len() - 4800..]);
    assert!(
        (25..40).contains(&first),
        "{first} cycles in the first 0.1 s"
    );
    assert!(last.abs_diff(44) <= 1, "{last} cycles in the last 0.1 s");
}

#[test]
fn changing_the_voice_count_releases_held_notes() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[on(60, 100), on(64, 100)], 4);
    run(&mut s, &[param(p::VOICES, 1.0)], 1);
    assert!(sounding_notes(&s).is_empty());
    // Mono now: a later note-off for 64 must not disturb anything.
    run(&mut s, &[on(67, 100), off(64)], 1);
    assert_eq!(sounding_notes(&s), vec![67]);
}

#[test]
fn param_events_apply_in_order_with_notes() {
    let mut s = synth(SynthPatch::sine());
    // Note first, then the voice change releases it: nothing held.
    run(&mut s, &[on(60, 100), param(p::VOICES, 4.0)], 1);
    assert!(sounding_notes(&s).is_empty());
    // Voice change first, then the note: held.
    run(&mut s, &[param(p::VOICES, 8.0), on(62, 100)], 1);
    assert_eq!(sounding_notes(&s), vec![62]);
}

#[test]
fn pan_and_trim() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[param(p::PAN, -1.0), on(69, 127)], 1);
    let (l, r) = run(&mut s, &[], blocks(0.3));
    assert!((peak(&l[l.len() / 2..]) - VOICE_GAIN).abs() < 0.005);
    assert_eq!(peak(&r[r.len() / 2..]), 0.0, "hard left");
    run(&mut s, &[param(p::PAN, 0.0), param(p::TRIM_DB, -6.0)], 1);
    let (l, r) = run(&mut s, &[], blocks(0.3));
    let want = VOICE_GAIN * dsp::db::db_to_gain(-6.0);
    assert!((peak(&l[l.len() / 2..]) - want).abs() < 0.005);
    assert!((peak(&r[r.len() / 2..]) - want).abs() < 0.005);
}

#[test]
fn level_changes_are_ramped() {
    let mut s = synth(SynthPatch::sine());
    let (mut all, _) = run(&mut s, &[on(69, 127)], blocks(0.1));
    all.extend(run(&mut s, &[param(p::osc(0, p::OSC_LEVEL), 0.0)], 10).0);
    all.extend(run(&mut s, &[param(p::osc(0, p::OSC_LEVEL), 1.0)], 10).0);
    all.extend(run(&mut s, &[param(p::TRIM_DB, -60.0)], 10).0);
    all.extend(run(&mut s, &[param(p::TRIM_DB, 0.0), param(p::PAN, 1.0)], 10).0);
    let bound = smooth_bound(&[69], VOICE_GAIN);
    assert!(max_step(&all) < bound, "{} vs {bound}", max_step(&all));
}

#[test]
fn waveform_and_detune_params_take_effect() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[on(69, 127)], 4);
    run(&mut s, &[param(p::osc(0, p::OSC_SEMIS), 12.0)], 1);
    assert!(
        (s.voices[0].osc_freq(0) - 880.0).abs() < 0.01,
        "a sounding voice follows detune"
    );
    run(
        &mut s,
        &[param(
            p::osc(0, p::OSC_WAVE),
            Waveform::Square.index() as f32,
        )],
        1,
    );
    assert_eq!(s.patch().oscs[0].wave, Waveform::Square);
    let (l, _) = run(&mut s, &[], blocks(0.2));
    // A square at this level sits at +-VOICE_GAIN most of the time.
    let near_peak = l
        .iter()
        .filter(|x| (x.abs() - VOICE_GAIN).abs() < 0.01)
        .count();
    assert!(near_peak > l.len() / 2, "{near_peak} of {}", l.len());
}

fn all_param_ids() -> Vec<u16> {
    [
        p::VOICES,
        p::LEGATO,
        p::GLIDE_S,
        p::VEL_SENS,
        p::PAN,
        p::TRIM_DB,
        p::NOISE_LEVEL,
        p::AMP_ATTACK_S,
        p::AMP_DECAY_S,
        p::AMP_SUSTAIN,
        p::AMP_RELEASE_S,
    ]
    .into_iter()
    .chain((0..p::OSCS).flat_map(|i| (0..5).map(move |f| p::osc(i, f))))
    .collect()
}

#[test]
fn hostile_params_never_produce_nan_or_runaway_output() {
    for v in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e30,
        -1e30,
        -0.0,
    ] {
        for id in all_param_ids() {
            let mut s = synth(SynthPatch::default());
            let events = [
                on(60, 127),
                on(127, 127),
                on(0, 1),
                param(id, v),
                on(64, 127),
            ];
            let (l, r) = run(&mut s, &events, 20);
            let patch = *s.patch();
            assert_eq!(
                patch,
                patch.sanitized(),
                "id {id:#x} = {v}: the patch stays in range"
            );
            // The loudest sane patch: 16 voices, 3 oscillators and noise at
            // full level, +12 dB trim. PolyBLEP overshoot is tiny.
            let bound = 16.0 * 4.0 * VOICE_GAIN * dsp::db::db_to_gain(12.0) * 1.01;
            assert!(
                l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < bound),
                "id {id:#x} = {v}"
            );
            for voice in s.voices.iter().filter(|v| !v.is_idle()) {
                for k in 0..OSCS {
                    let f = voice.osc_freq(k);
                    assert!(f.is_finite() && (0.0..=0.45 * SR + 1.0).contains(&f), "{f}");
                }
            }
        }
    }
}

#[test]
fn every_oscillator_has_its_own_detune_wave_and_level() {
    let mut patch = SynthPatch::sine();
    for (k, (semis, cents)) in [(0.0, 0.0), (7.0, 0.0), (-12.0, 50.0)]
        .into_iter()
        .enumerate()
    {
        patch.oscs[k] = OscSettings {
            wave: Waveform::Sine,
            level: 1.0,
            semis,
            cents,
            pulse_width: 0.5,
            ..OscSettings::default()
        };
    }
    let mut s = synth(patch);
    run(&mut s, &[on(69, 127)], 1);
    for (k, note) in [69.0f32, 76.0, 57.5].into_iter().enumerate() {
        let want = dsp::pitch::midi_to_hz(note);
        assert!(
            (s.voices[0].osc_freq(k) - want).abs() < 0.01,
            "osc {k}: {}",
            s.voices[0].osc_freq(k)
        );
    }
    // Only oscillator 2 audible: the output has its frequency.
    run(
        &mut s,
        &[
            param(p::osc(0, p::OSC_LEVEL), 0.0),
            param(p::osc(1, p::OSC_LEVEL), 0.0),
        ],
        blocks(0.2),
    );
    let (l, _) = run(&mut s, &[], blocks(1.0));
    let want = dsp::pitch::midi_to_hz(57.5);
    assert!(rising_crossings(&l[..48_000]).abs_diff(want.round() as usize) <= 1);
}

#[test]
fn noise_level_scales_the_noise() {
    let rms = |level: f32| {
        let mut patch = SynthPatch::sine();
        patch.oscs[0].level = 0.0;
        patch.noise_level = level;
        let mut s = synth(patch);
        let (l, _) = run(&mut s, &[on(60, 127)], blocks(0.5));
        let tail = &l[l.len() / 2..];
        (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
    };
    let (full, half, none) = (rms(0.5), rms(0.25), rms(0.0));
    assert!(full > 0.05 * VOICE_GAIN, "noise is audible: {full}");
    assert!((full / half - 2.0).abs() < 0.05, "{full} / {half}");
    assert_eq!(none, 0.0);
}

#[test]
fn out_of_range_pitches_still_release() {
    for voices in [16.0, 1.0] {
        let mut s = synth(SynthPatch::sine());
        run(&mut s, &[param(p::VOICES, voices), on(200, 100)], 4);
        assert_eq!(sounding_notes(&s), vec![127]);
        run(&mut s, &[off(200)], 1);
        assert!(sounding_notes(&s).is_empty(), "voices {voices}");
        run(&mut s, &[on(250, 100)], 1);
        run(&mut s, &[on(250, 0)], 1);
        assert!(sounding_notes(&s).is_empty(), "vel 0, voices {voices}");
    }
}

#[test]
fn pulse_width_changes_do_not_click() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].wave = Waveform::Square;
    let mut s = synth(patch);
    run(&mut s, &[on(45, 127)], blocks(0.2));
    let mut all = Vec::new();
    for pw in [0.1, 0.9, 0.3, 0.5] {
        all.extend(run(&mut s, &[param(p::osc(0, p::OSC_PULSE_WIDTH), pw)], 7).0);
        // Ramped over blocks, not switched: one block moves only part way.
        if pw != 0.5 {
            let ramp = s.bp.pulse_widths[0];
            assert!(
                (ramp.at(BLOCK) - pw).abs() > 0.01,
                "pw {pw} reached in one block"
            );
        }
    }
    // The square's own edge moves at most 2 * level in a sample. A width
    // jump adds the DC shift on top of an edge (up to 2.8 * level).
    let edge = 2.0 * VOICE_GAIN * 1.01;
    assert!(
        max_step(&all) <= edge,
        "{} vs one edge {edge}",
        max_step(&all)
    );
}

#[test]
fn a_restarted_voice_sounds_exactly_like_a_fresh_one() {
    // Phases reset and velocity taken directly when a voice starts from idle.
    let patch = SynthPatch {
        vel_sens: 1.0,
        voices: 1,
        ..SynthPatch::default()
    };
    let mut used = synth(patch);
    run(&mut used, &[on(60, 127)], 37);
    run(&mut used, &[off(60)], blocks(1.0));
    assert_eq!(used.active_voices(), 0);
    let second = run(&mut used, &[on(64, 32)], 20).0;
    let fresh = run(&mut synth(patch), &[on(64, 32)], 20).0;
    assert_eq!(second, fresh);
}

#[test]
fn mono_note_during_a_release_tail_does_not_glide() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.glide_s = 0.2;
    patch.amp_env.release_s = 2.0;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], 20);
    run(&mut s, &[off(60)], 5);
    assert!(!s.voices[0].is_idle(), "still releasing");
    run(&mut s, &[on(72, 100)], 1);
    assert_eq!(s.voices[0].pitch(), 72.0, "no keys were held: jump");
}

#[test]
fn frame_zero_params_shape_the_same_block() {
    let mut s = synth(SynthPatch::sine());
    run(
        &mut s,
        &[param(p::osc(0, p::OSC_LEVEL), 0.0), on(69, 127)],
        1,
    );
    assert!(
        s.bp.levels[0].step < 0.0,
        "the level ramp starts falling in this block"
    );
}

#[test]
fn ignores_params_for_other_targets() {
    let mut s = synth(SynthPatch::sine());
    let before = *s.patch();
    s.set_param(ParamId::master(p::PAN), 1.0);
    s.set_param(ParamId::new(ParamKind::Synth, 0, 2, p::PAN), 1.0); // an insert, not the synth
    s.set_param(ParamId::synth(0, 0x0FFF), 1.0);
    assert_eq!(*s.patch(), before);
}

#[test]
fn sixteen_voice_chord_with_noise_stays_finite_and_bounded() {
    let mut s = synth(SynthPatch {
        noise_level: 1.0,
        ..SynthPatch::default()
    });
    let events: Vec<TimedEvent> = (40..56).map(|n| on(n, 127)).collect();
    let (l, r) = run(&mut s, &events, blocks(0.5));
    assert_eq!(s.active_voices(), 16);
    // 16 voices, each at most (0.5 + 0.5 + 0.3 + 1.0) * VOICE_GAIN: no runaway.
    let bound = 16.0 * 2.3 * VOICE_GAIN;
    assert!(peak(&l) < bound && peak(&r) < bound);
    assert!(l.iter().all(|x| x.is_finite()));
}

// ---- Filter, filter envelope, LFO and routings (M3) ----

use dsp::lfo::LfoWave;
use dsp::svf::{FilterMode, MAX_RESONANCE};

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// High-frequency content relative to the level: the RMS of the first
/// difference over the RMS (about `2 pi f / sr` for a sine, so it grows with
/// the cutoff of a filtered noise or saw).
fn brightness(x: &[f32]) -> f32 {
    let d: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    rms(&d) / rms(x).max(1e-9)
}

fn secs(x: &[f32], from_s: f32, to_s: f32) -> &[f32] {
    &x[(from_s * SR) as usize..(to_s * SR) as usize]
}

/// Frequency of `x` over a window, from rising zero crossings.
fn window_hz(x: &[f32]) -> f32 {
    let crossings: Vec<usize> = x
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, _)| i)
        .collect();
    let n = crossings.len();
    assert!(n >= 3, "too few cycles");
    (n - 1) as f32 * SR / (crossings[n - 1] - crossings[0]) as f32
}

/// Min and max of `window_hz` over `win_s` windows of `x` starting at `from_s`.
fn hz_range(x: &[f32], from_s: f32, to_s: f32, win_s: f32) -> (f32, f32) {
    let mut t = from_s;
    let (mut lo, mut hi) = (f32::MAX, 0.0f32);
    while t + win_s <= to_s {
        let hz = window_hz(secs(x, t, t + win_s));
        lo = lo.min(hz);
        hi = hi.max(hz);
        t += win_s;
    }
    (lo, hi)
}

/// Noise only, sustained, an open-ish low-pass at `cutoff_hz`, nothing else
/// moving the cutoff: brightness then follows the cutoff alone.
fn noise_patch(cutoff_hz: f32) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].level = 0.0;
    patch.noise_level = 1.0;
    patch.amp_env = dsp::adsr::AdsrParams {
        attack_s: 0.001,
        decay_s: 0.05,
        sustain: 1.0,
        release_s: 0.05,
    };
    patch.filter.cutoff_hz = cutoff_hz;
    patch
}

fn saw_patch(cutoff_hz: f32) -> SynthPatch {
    let mut patch = noise_patch(cutoff_hz);
    patch.noise_level = 0.0;
    patch.oscs[0].wave = Waveform::Saw;
    patch.oscs[0].level = 1.0;
    patch
}

#[test]
fn the_filter_cuts_highs_and_the_modes_differ() {
    let bright = |mode: FilterMode, cutoff_hz: f32| {
        let mut patch = noise_patch(cutoff_hz);
        patch.filter.mode = mode;
        let (l, _) = run(&mut synth(patch), &[on(60, 127)], blocks(0.5));
        brightness(secs(&l, 0.1, 0.5))
    };
    let open = bright(FilterMode::LowPass, 20_000.0);
    let low = bright(FilterMode::LowPass, 500.0);
    assert!(low < open * 0.3, "{low} vs {open}");
    assert!(bright(FilterMode::HighPass, 2000.0) > open * 0.9);
    assert!(bright(FilterMode::HighPass, 500.0) > low * 3.0);
    // A 100 Hz sine through a high-pass at 5 kHz nearly vanishes.
    let mut patch = SynthPatch::sine();
    patch.filter.mode = FilterMode::HighPass;
    patch.filter.cutoff_hz = 5000.0;
    let (l, _) = run(&mut synth(patch), &[on(43, 127)], blocks(0.3));
    assert!(peak(secs(&l, 0.1, 0.3)) < 0.01 * VOICE_GAIN * 10.0);
}

#[test]
fn the_filter_envelope_opens_the_filter_after_note_on() {
    let bright_at = |env_oct: f32| {
        let mut patch = saw_patch(300.0);
        patch.filter_env = dsp::adsr::AdsrParams {
            attack_s: 0.005,
            decay_s: 1.0,
            sustain: 0.0,
            release_s: 0.1,
        };
        patch.routing.filter_env_oct = env_oct;
        let (l, _) = run(&mut synth(patch), &[on(48, 127)], blocks(1.2));
        (
            brightness(secs(&l, 0.02, 0.08)),
            brightness(secs(&l, 1.0, 1.2)),
        )
    };
    let (early, late) = bright_at(4.0);
    assert!(early > late * 2.0, "early {early}, late {late}");
    let (early0, late0) = bright_at(0.0);
    assert!((early0 - late0).abs() < 0.1 * late0, "{early0} vs {late0}");
    assert!(
        (late - late0).abs() < 0.1 * late0,
        "back to the base cutoff"
    );
}

#[test]
fn keytrack_raises_the_cutoff_for_higher_notes() {
    let ratio = |keytrack: f32| {
        let mut patch = noise_patch(1000.0);
        patch.filter.keytrack = keytrack;
        let at = |note| {
            let (l, _) = run(&mut synth(patch), &[on(note, 127)], blocks(0.4));
            brightness(secs(&l, 0.1, 0.4))
        };
        at(84) / at(48)
    };
    assert!((ratio(0.0) - 1.0).abs() < 0.01, "{}", ratio(0.0));
    assert!(ratio(1.0) > 2.0, "{}", ratio(1.0));
    assert!(ratio(0.5) > 1.3 && ratio(0.5) < ratio(1.0));
}

#[test]
fn harder_notes_are_brighter_with_velocity_routing() {
    let at = |routing: f32, vel: u8| {
        let mut patch = noise_patch(800.0);
        patch.routing.vel_to_cutoff_oct = routing;
        let (l, _) = run(&mut synth(patch), &[on(60, vel)], blocks(0.4));
        brightness(secs(&l, 0.1, 0.4))
    };
    assert!((at(0.0, 127) - at(0.0, 20)).abs() < 1e-3 * at(0.0, 20));
    assert!(at(3.0, 127) > at(3.0, 20) * 2.0);
    assert!(
        at(-3.0, 127) < at(-3.0, 20) * 0.5,
        "negative amount inverts"
    );
}

#[test]
fn lfo_to_pitch_makes_vibrato_of_the_right_depth() {
    let mut patch = SynthPatch::sine();
    patch.lfo.rate_hz = 2.0;
    patch.routing.lfo_to_pitch_semis = 2.0;
    let (l, _) = run(&mut synth(patch), &[on(93, 127)], blocks(1.5));
    let base = dsp::pitch::midi_to_hz(93.0);
    let (lo, hi) = hz_range(&l, 0.1, 1.5, 0.02);
    let want_hi = base * 2.0f32.powf(2.0 / 12.0);
    let want_lo = base * 2.0f32.powf(-2.0 / 12.0);
    assert!((hi / want_hi - 1.0).abs() < 0.03, "{hi} vs {want_hi}");
    assert!((lo / want_lo - 1.0).abs() < 0.03, "{lo} vs {want_lo}");
    // No amount, no vibrato.
    patch.routing.lfo_to_pitch_semis = 0.0;
    let (l, _) = run(&mut synth(patch), &[on(93, 127)], blocks(1.5));
    let (lo, hi) = hz_range(&l, 0.1, 1.5, 0.02);
    assert!(hi / lo < 1.01);
}

#[test]
fn lfo_to_amp_is_a_tremolo_of_the_right_depth() {
    let swing = |amount: f32| {
        let mut patch = SynthPatch::sine();
        patch.lfo.rate_hz = 5.0;
        patch.routing.lfo_to_amp = amount;
        let (l, _) = run(&mut synth(patch), &[on(69, 127)], blocks(1.0));
        let tail = secs(&l, 0.1, 1.0);
        let peaks: Vec<f32> = tail.chunks(192).map(peak).collect(); // 4 ms: 1.8 cycles
        let hi = peaks.iter().fold(0.0f32, |m, v| m.max(*v));
        let lo = peaks.iter().fold(f32::MAX, |m, v| m.min(*v));
        (lo / hi, hi)
    };
    let (ratio, hi) = swing(0.0);
    assert!(ratio > 0.95 && (hi - VOICE_GAIN).abs() < 0.01);
    let (ratio, hi) = swing(1.0);
    assert!(ratio < 0.1, "full depth swings to silence: {ratio}");
    assert!(hi <= VOICE_GAIN * 1.01, "never louder than without");
    let (ratio, _) = swing(0.5);
    assert!((ratio - 0.5).abs() < 0.08, "{ratio}");
}

#[test]
fn lfo_to_pulse_width_changes_the_duty_cycle() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].wave = Waveform::Square;
    patch.lfo.rate_hz = 0.5;
    patch.routing.lfo_to_pw = 0.4;
    let (l, _) = run(&mut synth(patch), &[on(43, 127)], blocks(2.2));
    let duty = |t: f32| {
        let w = secs(&l, t, t + 0.1);
        w.iter().filter(|v| **v > 0.0).count() as f32 / w.len() as f32
    };
    let (start, up, down) = (duty(0.0), duty(0.45), duty(1.45));
    assert!(
        (start - 0.5).abs() < 0.1,
        "starts at the base width: {start}"
    );
    assert!((up - 0.5).abs() > 0.3 && (down - 0.5).abs() > 0.3);
    assert!(
        (up - 0.5) * (down - 0.5) < 0.0,
        "swings both ways: {up} {down}"
    );
}

#[test]
fn the_lfo_fade_starts_at_zero_modulation() {
    let mut patch = SynthPatch::sine();
    patch.lfo.rate_hz = 2.0;
    patch.lfo.fade_s = 1.0;
    patch.routing.lfo_to_pitch_semis = 12.0;
    let (l, _) = run(&mut synth(patch), &[on(81, 127)], blocks(3.0));
    let base = dsp::pitch::midi_to_hz(81.0);
    let (lo, hi) = hz_range(&l, 0.02, 0.06, 0.02);
    assert!(lo / base > 0.97 && hi / base < 1.03, "{lo} {hi} vs {base}");
    let (lo, hi) = hz_range(&l, 1.2, 3.0, 0.02);
    assert!(hi / base > 1.5 && lo / base < 0.7, "{lo} {hi}");
    // Without a fade the first window already moves (a square LFO sits at +1).
    patch.lfo.fade_s = 0.0;
    patch.lfo.wave = LfoWave::Square;
    let (l, _) = run(&mut synth(patch), &[on(81, 127)], blocks(0.3));
    assert!(window_hz(secs(&l, 0.05, 0.1)) / base > 1.9);
}

#[test]
fn retrigger_aligns_the_lfo_to_each_note_and_free_running_does_not() {
    let two_notes = |retrigger: bool| {
        let mut patch = SynthPatch::sine();
        patch.lfo.rate_hz = 3.0;
        patch.lfo.retrigger = retrigger;
        patch.routing.lfo_to_pitch_semis = 3.0;
        patch.routing.lfo_to_cutoff_oct = 1.0;
        patch.routing.lfo_to_amp = 0.5;
        patch.filter.cutoff_hz = 3000.0;
        let mut s = synth(patch);
        let first = run(&mut s, &[on(69, 100)], 100).0;
        run(&mut s, &[off(69)], blocks(1.0));
        assert_eq!(s.active_voices(), 0);
        run(&mut s, &[], 37); // an arbitrary silent gap
        let second = run(&mut s, &[on(69, 100)], 100).0;
        (first, second)
    };
    let (a, b) = two_notes(true);
    assert_eq!(a, b, "same note, same modulation");
    let (a, b) = two_notes(false);
    let diff = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max);
    assert!(
        diff > 0.01,
        "free-running LFO differs between notes: {diff}"
    );
}

#[test]
fn sample_and_hold_lfo_steps_the_pitch() {
    let mut patch = SynthPatch::sine();
    patch.lfo.wave = LfoWave::SampleAndHold;
    patch.lfo.rate_hz = 4.0;
    patch.routing.lfo_to_pitch_semis = 12.0;
    let (l, _) = run(&mut synth(patch), &[on(81, 127)], blocks(2.0));
    // Within a hold (250 ms) the pitch is constant, across holds it differs.
    let hold = |t: f32| window_hz(secs(&l, t, t + 0.05));
    let held: Vec<f32> = (0..6).map(|k| hold(0.05 + 0.25 * k as f32)).collect();
    assert!(held.windows(2).any(|w| (w[0] / w[1] - 1.0).abs() > 0.05));
    assert!((hold(0.06) / hold(0.2) - 1.0).abs() < 0.02);
}

#[test]
fn every_filter_and_modulation_param_reaches_the_patch_live() {
    let mut s = synth(SynthPatch::default());
    let set = |s: &mut SynthInstrument, id: u16, v: f32| s.set_param(ParamId::synth(0, id), v);
    for (id, v) in [
        (p::FILTER_MODE, 3.0),
        (p::FILTER_CUTOFF_HZ, 777.0),
        (p::FILTER_RESONANCE, 0.5),
        (p::FILTER_KEYTRACK, 0.25),
        (p::FILTER_DRIVE, 0.75),
        (p::FILTER_ATTACK_S, 0.02),
        (p::FILTER_DECAY_S, 0.03),
        (p::FILTER_SUSTAIN, 0.4),
        (p::FILTER_RELEASE_S, 0.05),
        (p::LFO_WAVE, 3.0),
        (p::LFO_RATE_HZ, 9.0),
        (p::LFO_RETRIGGER, 1.0),
        (p::LFO_FADE_S, 0.5),
        (p::FILTER_ENV_OCT, -1.5),
        (p::LFO_TO_PITCH_SEMIS, 1.5),
        (p::LFO_TO_CUTOFF_OCT, 2.5),
        (p::LFO_TO_AMP, 0.5),
        (p::LFO_TO_PW, 0.1),
        (p::VEL_TO_CUTOFF_OCT, -2.0),
    ] {
        set(&mut s, id, v);
    }
    let patch = s.patch();
    assert_eq!(patch.filter.mode, FilterMode::Notch);
    assert_eq!(
        (patch.filter.cutoff_hz, patch.filter.resonance),
        (777.0, 0.5)
    );
    assert_eq!((patch.filter.keytrack, patch.filter.drive), (0.25, 0.75));
    assert_eq!(patch.filter_env.attack_s, 0.02);
    assert_eq!(patch.filter_env.decay_s, 0.03);
    assert_eq!(patch.filter_env.sustain, 0.4);
    assert_eq!(patch.filter_env.release_s, 0.05);
    assert_eq!(patch.lfo.wave, LfoWave::Square);
    assert_eq!((patch.lfo.rate_hz, patch.lfo.fade_s), (9.0, 0.5));
    assert!(patch.lfo.retrigger);
    assert_eq!(patch.routing.filter_env_oct, -1.5);
    assert_eq!(patch.routing.lfo_to_pitch_semis, 1.5);
    assert_eq!(patch.routing.lfo_to_cutoff_oct, 2.5);
    assert_eq!(patch.routing.lfo_to_amp, 0.5);
    assert_eq!(patch.routing.lfo_to_pw, 0.1);
    assert_eq!(patch.routing.vel_to_cutoff_oct, -2.0);
    // The block parameters follow the patch.
    assert_eq!(s.bp.filter_mode, FilterMode::Notch);
    assert_eq!(s.bp.lfo, s.patch().lfo);
    assert_eq!(s.bp.routing, s.patch().routing);
    assert_eq!((s.bp.keytrack, s.bp.drive), (0.25, 0.75));
    // The filter envelope reaches sounding voices.
    run(&mut s, &[on(60, 100)], 2);
    set(&mut s, p::FILTER_SUSTAIN, 0.9);
    assert_eq!(s.voices[0].filter_env_params().sustain, 0.9);
    // Out of range values are clamped, hostile ones ignored.
    set(&mut s, p::FILTER_RESONANCE, 5.0);
    set(&mut s, p::FILTER_CUTOFF_HZ, f32::NAN);
    set(&mut s, p::LFO_WAVE, 9.0);
    assert_eq!(s.patch().filter.resonance, MAX_RESONANCE);
    assert_eq!(s.patch().filter.cutoff_hz, 2000.0);
    assert_eq!(s.patch().lfo.wave, LfoWave::Square);
}

#[test]
fn live_cutoff_changes_do_not_click() {
    let steady = |cutoff_hz: f32| {
        let (l, _) = run(
            &mut synth(saw_patch(cutoff_hz)),
            &[on(45, 127)],
            blocks(0.5),
        );
        max_step(secs(&l, 0.2, 0.5))
    };
    let (dark, bright) = (steady(200.0), steady(8000.0));
    for (from, to) in [(200.0, 8000.0), (8000.0, 200.0)] {
        let mut s = synth(saw_patch(from));
        run(&mut s, &[on(45, 127)], blocks(0.3));
        let (l, _) = run(&mut s, &[param(p::FILTER_CUTOFF_HZ, to)], blocks(0.3));
        assert!(
            max_step(&l) <= bright.max(dark) * 1.05,
            "{from} -> {to}: step {} vs {bright}",
            max_step(&l)
        );
    }
    // Resonance moves smoothly too.
    let mut s = synth(saw_patch(1000.0));
    run(&mut s, &[on(45, 127)], blocks(0.3));
    let (l, _) = run(&mut s, &[param(p::FILTER_RESONANCE, 0.9)], blocks(0.3));
    assert!(l.iter().all(|x| x.is_finite()));
}

#[test]
fn a_resonant_modulated_sweep_with_all_voices_stays_finite_and_bounded() {
    let mut patch = SynthPatch {
        noise_level: 0.5,
        ..SynthPatch::default()
    };
    patch.filter.resonance = MAX_RESONANCE;
    patch.filter.cutoff_hz = 400.0;
    patch.filter.drive = 0.5;
    patch.lfo.rate_hz = 7.0;
    patch.lfo.wave = LfoWave::Saw;
    patch.routing.lfo_to_cutoff_oct = 5.0;
    patch.routing.filter_env_oct = 5.0;
    patch.routing.lfo_to_pitch_semis = 12.0;
    patch.routing.lfo_to_amp = 0.5;
    let mut s = synth(patch);
    let chord: Vec<TimedEvent> = (36..52).map(|n| on(n, 127)).collect();
    let mut all = run(&mut s, &chord, blocks(1.5)).0;
    for mode in 0..4 {
        all.extend(run(&mut s, &[param(p::FILTER_MODE, mode as f32)], blocks(0.5)).0);
    }
    run(
        &mut s,
        &[param(p::LFO_WAVE, 4.0), param(p::FILTER_CUTOFF_HZ, 20.0)],
        blocks(0.5),
    );
    all.extend(run(&mut s, &[param(p::FILTER_CUTOFF_HZ, 20_000.0)], blocks(0.5)).0);
    assert_eq!(s.active_voices(), 16);
    assert!(all.iter().all(|x| x.is_finite()));
    // Each voice is bounded by its input (1.8) times the peak of a 0.98
    // resonance (1/k = 25) times VOICE_GAIN; the drive soft-clips below that.
    let bound = 16.0 * 1.8 * 25.0 * VOICE_GAIN;
    assert!(peak(&all) < bound, "peak {}", peak(&all));
}

#[test]
fn a_voice_started_from_idle_forgets_the_filter_state() {
    let mut patch = saw_patch(2000.0);
    patch.filter.resonance = 0.9;
    patch.voices = 1;
    let mut used = synth(patch);
    run(&mut used, &[on(60, 127)], 40);
    run(&mut used, &[off(60)], blocks(1.0));
    assert_eq!(used.active_voices(), 0);
    let second = run(&mut used, &[on(60, 127)], 20).0;
    let fresh = run(&mut synth(patch), &[on(60, 127)], 20).0;
    assert_eq!(second, fresh);
}

#[test]
fn legato_keeps_the_filter_envelope_and_lfo_fade_going() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.legato = true;
    patch.lfo.fade_s = 1.0;
    patch.lfo.rate_hz = 2.0;
    patch.routing.lfo_to_pitch_semis = 12.0;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(1.0));
    let before = s.voices[0].fade_elapsed_s();
    run(&mut s, &[on(64, 100)], 1);
    assert!(s.voices[0].fade_elapsed_s() >= before, "legato: no restart");
    patch.legato = false;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(1.0));
    run(&mut s, &[on(64, 100)], 1);
    assert!(s.voices[0].fade_elapsed_s() < 0.01, "retriggered: restart");
}

// ---- Review follow-ups: mid-block starts, tremolo, routing coverage ----

fn on_at(frame: u8, pitch: u8, vel: u8) -> TimedEvent {
    TimedEvent {
        frame: u16::from(frame),
        event: NoteEvent::On { pitch, vel },
    }
}

/// Renders `n` blocks with `events` in the first, one frame at a time, and
/// returns the first voice's tremolo gain after each frame.
fn trem_trace(s: &mut SynthInstrument, events: &[NoteEvent], n: usize) -> Vec<f32> {
    for e in events {
        s.handle(*e);
    }
    let mut buf = StereoBuf::SILENT;
    let mut trace = Vec::new();
    for _ in 0..n {
        s.start_ramps();
        for i in 0..BLOCK {
            s.render_range(&mut buf, i, i + 1);
            trace.push(s.voices[0].trem());
        }
    }
    trace
}

fn note_on_event(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 127 }
}

/// A 20 Hz low-pass saw: whatever the filter is doing in the first frames
/// shows in the level.
fn slow_filter_patch() -> SynthPatch {
    let mut patch = saw_patch(20.0);
    patch.filter.keytrack = 0.0;
    patch.routing.filter_env_oct = 4.0; // a used voice ends its note wide open
    patch.filter_env = dsp::adsr::AdsrParams {
        attack_s: 0.001,
        decay_s: 0.01,
        sustain: 1.0,
        release_s: 0.05,
    };
    patch
}

#[test]
fn a_note_on_mid_grid_does_not_use_stale_filter_coefficients() {
    // Frame 3 is not on the 16-frame control grid. The 20 Hz filter passes
    // almost nothing at the start, so the first frames must stay tiny (stale
    // 1 kHz coefficients gave about 3e-3).
    for k in [1u8, 3, 15, 17, 40, 63] {
        let mut s = synth(slow_filter_patch());
        let (l, _) = run(&mut s, &[on_at(k, 60, 127)], 2);
        let early = &l[usize::from(k)..usize::from(k) + 13];
        assert!(peak(early) < 1e-4, "start at {k}: peak {}", peak(early));
    }
}

#[test]
fn a_started_voice_ignores_its_history_at_any_frame() {
    let patch = slow_filter_patch();
    for k in [1u8, 5, 15, 17, 63] {
        let first_blocks = |s: &mut SynthInstrument| {
            let start = [on_at(k, 60, 127)];
            let mut out = Vec::new();
            for b in 0..2 {
                let mut buf = StereoBuf::SILENT;
                s.render(if b == 0 { &start } else { &[] }, &mut buf);
                out.extend_from_slice(&buf.l);
            }
            out
        };
        let fresh = first_blocks(&mut synth(patch));
        // A voice that played a long note with the filter wide open first.
        let mut used = synth(patch);
        run(&mut used, &[on(72, 127)], blocks(0.3));
        run(&mut used, &[off(72)], blocks(1.0));
        assert_eq!(used.active_voices(), 0);
        let reused = first_blocks(&mut used);
        assert_eq!(fresh, reused, "start at frame {k}");
    }
}

#[test]
fn the_tremolo_follows_the_lfo_smoothly_and_with_the_right_sign() {
    let mut patch = SynthPatch::sine();
    patch.lfo.rate_hz = 20.0;
    patch.lfo.retrigger = true;
    patch.routing.lfo_to_amp = 1.0;
    let mut s = synth(patch);
    let trace = trem_trace(&mut s, &[note_on_event(69)], 200);
    // The gain at frame 16k is the previous tick's target: sine at that phase.
    for k in 1..400usize {
        let phase = (k - 1) as f64 * 16.0 / f64::from(SR) * 20.0;
        let want = 1.0 - (0.5 + 0.5 * (phase * std::f64::consts::TAU).sin());
        let got = f64::from(trace[16 * k]);
        assert!((got - want).abs() < 2e-3, "tick {k}: {got} vs {want}");
    }
    // Linear between ticks: no step beyond the LFO's steepest slope per frame
    // (0.5 * 2 pi * 20 / sr = 0.0013; the zipper without ramping is 0.02).
    let steps = max_step(&trace[16..]); // the first tick ramps in from 1
    assert!(steps < 0.0015, "max step {steps}");
}

#[test]
fn a_tremolo_with_a_long_fade_starts_at_full_level() {
    let mut patch = SynthPatch::sine();
    patch.lfo.rate_hz = 5.0;
    patch.lfo.fade_s = 10.0; // the longest allowed
    patch.routing.lfo_to_amp = 1.0;
    let mut s = synth(patch);
    let trace = trem_trace(&mut s, &[note_on_event(69)], 40);
    assert!(
        trace.iter().all(|m| *m > 0.99),
        "the fade scales the depth: min {}",
        trace.iter().fold(1.0f32, |a, b| a.min(*b))
    );
    let (l, _) = run(&mut synth(patch), &[on(69, 127)], blocks(0.3));
    assert!(peak(secs(&l, 0.1, 0.3)) > VOICE_GAIN * 0.99);
    // Fully faded in, the depth is the whole amount.
    patch.lfo.fade_s = 0.01;
    let trace = trem_trace(&mut synth(patch), &[note_on_event(69)], 400);
    assert!(trace.iter().skip(2000).any(|m| *m < 0.05), "swings to ~0");
}

#[test]
fn lfo_to_cutoff_opens_and_closes_the_filter_in_step_with_the_lfo() {
    let level_in_halves = |amount: f32| {
        let mut patch = SynthPatch::sine();
        patch.filter.cutoff_hz = 1000.0;
        patch.lfo.wave = LfoWave::Square; // +1 for the first half cycle
        patch.lfo.rate_hz = 2.0;
        patch.lfo.retrigger = true;
        patch.routing.lfo_to_cutoff_oct = amount;
        let (l, _) = run(&mut synth(patch), &[on(83, 127)], blocks(0.6));
        (rms(secs(&l, 0.05, 0.2)), rms(secs(&l, 0.3, 0.45)))
    };
    let (up, down) = level_in_halves(2.0);
    assert!(up > down * 3.0, "+1 half {up}, -1 half {down}");
    let (up, down) = level_in_halves(-2.0);
    assert!(down > up * 3.0, "inverted: {up} {down}");
    let (a, b) = level_in_halves(0.0);
    assert!((a / b - 1.0).abs() < 0.05);
}

#[test]
fn lfo_to_pulse_width_moves_the_width_up_for_a_positive_lfo() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].wave = Waveform::Square;
    patch.lfo.wave = LfoWave::Square;
    patch.lfo.rate_hz = 1.0;
    patch.lfo.retrigger = true;
    patch.routing.lfo_to_pw = 0.3;
    let (l, _) = run(&mut synth(patch), &[on(43, 127)], blocks(1.0));
    let duty = |t: f32| {
        let w = secs(&l, t, t + 0.1);
        w.iter().filter(|v| **v > 0.0).count() as f32 / w.len() as f32
    };
    assert!((duty(0.1) - 0.8).abs() < 0.05, "first half {}", duty(0.1));
    assert!((duty(0.6) - 0.2).abs() < 0.05, "second half {}", duty(0.6));
}

/// Distortion of a sine at `hz`: the energy outside the fundamental over the
/// energy in it, from a projection on sin and cos over whole cycles.
fn thd(x: &[f32], hz: f32) -> f32 {
    let w = std::f64::consts::TAU * f64::from(hz) / f64::from(SR);
    let (mut c, mut s) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        c += f64::from(*v) * (w * i as f64).cos();
        s += f64::from(*v) * (w * i as f64).sin();
    }
    let n = x.len() as f64;
    let fund = 2.0 * (c * c + s * s).sqrt() / n; // amplitude
    let total = (2.0 * x.iter().map(|v| f64::from(v * v)).sum::<f64>() / n).sqrt();
    (((total * total - fund * fund).max(0.0)).sqrt() / fund) as f32
}

#[test]
fn filter_drive_distorts_a_quiet_sine_and_zero_drive_does_not() {
    let distortion = |drive: f32| {
        let mut patch = SynthPatch::sine();
        patch.oscs[0].level = 0.1;
        patch.filter.drive = drive;
        let (l, _) = run(&mut synth(patch), &[on(69, 127)], blocks(0.5));
        // Whole cycles of the oscillator's frequency.
        let hz = dsp::pitch::midi_to_hz(69.0);
        let n = (SR / hz * 40.0) as usize;
        let start = (0.2 * SR) as usize;
        thd(&l[start..start + n], hz)
    };
    assert!(distortion(0.0) < 0.005, "{}", distortion(0.0));
    assert!(distortion(1.0) > 0.02, "{}", distortion(1.0));
}

#[test]
fn resonance_reaches_the_voice_from_the_patch_and_from_set_param() {
    let at_cutoff = |s: &mut SynthInstrument, events: &[TimedEvent]| {
        let (l, _) = run(s, events, blocks(0.4));
        peak(secs(&l, 0.2, 0.4))
    };
    let mut patch = SynthPatch::sine();
    patch.filter.cutoff_hz = dsp::pitch::midi_to_hz(83.0);
    let flat = at_cutoff(&mut synth(patch), &[on(83, 127)]);
    patch.filter.resonance = 0.9;
    let peaky = at_cutoff(&mut synth(patch), &[on(83, 127)]);
    assert!(peaky > flat * 2.0, "{peaky} vs {flat} (> 6 dB)");
    // Through a live parameter change.
    patch.filter.resonance = 0.0;
    let mut s = synth(patch);
    run(&mut s, &[on(83, 127)], blocks(0.2));
    let live = at_cutoff(&mut s, &[param(p::FILTER_RESONANCE, 0.9)]);
    assert!(live > flat * 2.0, "{live} vs {flat}");
}

#[test]
fn keytrack_moves_a_resonant_peak_one_octave_per_octave_of_the_glided_pitch() {
    let peak_hz = |note: u8| {
        let mut patch = noise_patch(500.0);
        patch.filter.resonance = 0.97;
        patch.filter.keytrack = 1.0;
        let (l, _) = run(&mut synth(patch), &[on(note, 127)], blocks(0.6));
        window_hz(secs(&l, 0.2, 0.6))
    };
    let (low, high) = (peak_hz(60), peak_hz(72));
    assert!((low / 500.0 - 1.0).abs() < 0.08, "{low}");
    assert!((high / low / 2.0 - 1.0).abs() < 0.06, "{low} -> {high}");
    // Mono with glide: the cutoff follows the gliding pitch, not the target.
    let mut patch = noise_patch(500.0);
    patch.filter.resonance = 0.97;
    patch.filter.keytrack = 1.0;
    patch.voices = 1;
    patch.glide_s = 0.3;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 127)], blocks(0.4));
    let (l, _) = run(&mut s, &[on(72, 127)], blocks(0.2));
    let mid = window_hz(secs(&l, 0.05, 0.15));
    assert!(mid > low * 1.05 && mid < high * 0.85, "mid-glide {mid}");
}

#[test]
fn the_filter_envelope_releases_with_the_note_and_on_panic() {
    let mut patch = saw_patch(300.0);
    patch.amp_env.release_s = 2.0;
    patch.filter_env = dsp::adsr::AdsrParams {
        attack_s: 0.001,
        decay_s: 0.01,
        sustain: 1.0,
        release_s: 0.01,
    };
    patch.routing.filter_env_oct = 4.0;
    let mut closed_patch = patch;
    closed_patch.routing.filter_env_oct = 0.0;
    let brightness_at = |patch: SynthPatch, from_s: f32, to_s: f32| {
        let mut s = synth(patch);
        let mut l = run(&mut s, &[on(48, 127)], blocks(0.5)).0;
        l.extend(run(&mut s, &[off(48)], blocks(0.5)).0);
        brightness(secs(&l, from_s, to_s))
    };
    let held = brightness_at(patch, 0.3, 0.5);
    let base = brightness_at(closed_patch, 0.3, 0.5);
    assert!(held > base * 2.0, "held {held}, closed {base}");
    let released = brightness_at(patch, 0.7, 0.9);
    let base = brightness_at(closed_patch, 0.7, 0.9);
    assert!(released < base * 1.15, "released {released}, base {base}");
    // Panic releases the filter envelope too.
    let mut s = synth(patch);
    run(&mut s, &[on(48, 127)], blocks(0.3));
    assert!(s.voices[0].filter_env_level() > 0.9);
    s.all_notes_off();
    run(&mut s, &[], blocks(PANIC_RELEASE_S * 2.0));
    assert!(s.voices[0].filter_env_level() < 0.01);
}

#[test]
fn a_mono_retrigger_back_to_a_held_key_restarts_the_filter_envelope_and_fade() {
    let mut patch = SynthPatch::sine();
    patch.voices = 1;
    patch.legato = false;
    patch.lfo.fade_s = 1.0;
    patch.filter_env = dsp::adsr::AdsrParams {
        attack_s: 0.01,
        decay_s: 0.05,
        sustain: 0.5,
        release_s: 0.1,
    };
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.5));
    run(&mut s, &[on(64, 100)], blocks(0.5));
    assert_eq!(s.voices[0].filter_env_stage(), Stage::Sustain);
    assert!(s.voices[0].fade_elapsed_s() > 0.4);
    // Releasing the top key returns to the held one with a new attack.
    run(&mut s, &[off(64)], 1);
    assert_eq!(s.voices[0].note(), 60);
    assert_eq!(s.voices[0].filter_env_stage(), Stage::Attack);
    assert!(s.voices[0].fade_elapsed_s() < 0.01);
}

#[test]
fn velocity_reaches_the_cutoff_of_a_mono_voice() {
    let bright = |held: Option<u8>, vel: u8| {
        let mut patch = noise_patch(800.0);
        patch.voices = 1;
        patch.legato = false;
        patch.routing.vel_to_cutoff_oct = 3.0;
        let mut s = synth(patch);
        if let Some(v) = held {
            run(&mut s, &[on(55, v)], 2);
        }
        let (l, _) = run(&mut s, &[on(60, vel)], blocks(0.4));
        brightness(secs(&l, 0.1, 0.4))
    };
    for held in [None, Some(64)] {
        assert!(
            bright(held, 127) > bright(held, 20) * 2.0,
            "held key {held:?}"
        );
    }
}

#[test]
fn each_discrete_param_reaches_the_block_params_on_its_own() {
    for (id, v) in [
        (p::FILTER_MODE, 2.0),
        (p::FILTER_KEYTRACK, 0.3),
        (p::FILTER_DRIVE, 0.6),
        (p::LFO_WAVE, 2.0),
        (p::LFO_RATE_HZ, 7.0),
        (p::LFO_RETRIGGER, 1.0),
        (p::LFO_FADE_S, 0.4),
        (p::FILTER_ENV_OCT, -2.0),
        (p::LFO_TO_PITCH_SEMIS, 1.0),
        (p::LFO_TO_CUTOFF_OCT, 1.0),
        (p::LFO_TO_AMP, 0.3),
        (p::LFO_TO_PW, 0.2),
        (p::VEL_TO_CUTOFF_OCT, -1.0),
        (p::osc(1, p::OSC_WAVE), 3.0),
        (p::osc(2, p::OSC_SEMIS), 7.0),
    ] {
        let mut s = synth(SynthPatch::default());
        let before = *s.patch();
        s.set_param(ParamId::synth(0, id), v);
        assert_ne!(*s.patch(), before, "{id:#06x} changed nothing");
        let bp = &s.bp;
        assert_eq!(bp.filter_mode, s.patch().filter.mode, "{id:#06x}");
        assert_eq!(bp.keytrack, s.patch().filter.keytrack, "{id:#06x}");
        assert_eq!(bp.drive, s.patch().filter.drive, "{id:#06x}");
        assert_eq!(bp.lfo, s.patch().lfo, "{id:#06x}");
        assert_eq!(bp.routing, s.patch().routing, "{id:#06x}");
        for (wave, osc) in bp.waves.iter().zip(&s.patch().oscs) {
            assert_eq!(*wave, osc.wave, "{id:#06x}");
        }
    }
}
