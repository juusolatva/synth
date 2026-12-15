use dsp::adsr::Stage;
use dsp::osc::Waveform;
use project::ids::synth as p;

use super::voice::PANIC_RELEASE_S;
use super::*;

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
