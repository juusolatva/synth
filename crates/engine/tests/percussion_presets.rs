//! The drum presets (PLAN.md 3.7): where their energy sits and how loud they
//! are once the gain smoothers have settled.

use engine::synth::{SynthPatch, compile_patch};
use engine::{Command, Engine, EngineConfig, PatchSwap};
use project::patch::presets;

const SR: u32 = 48_000;
const SECOND: usize = SR as usize;

/// Left channel of `hits` notes at velocity 127, one per second, rendered
/// after a second of silence so the patch change has settled.
fn render_hits(name: &str, hits: usize) -> Vec<f32> {
    let spec = presets::factory()
        .into_iter()
        .find(|p| p.name == name)
        .expect(name);
    let patch = compile_patch(&spec);
    let (mut e, mut h) =
        Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::default());
    h.send(Command::SetPatch(Box::new(PatchSwap { track: 0, patch })))
        .unwrap();
    let mut second = vec![0.0f32; 2 * SECOND];
    e.process(&mut second);
    let mut left: Vec<f32> = Vec::with_capacity(hits * SECOND);
    for _ in 0..hits {
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 127,
        })
        .unwrap();
        e.process(&mut second);
        left.extend(second.iter().step_by(2));
    }
    assert!(left.iter().all(|x| x.is_finite()), "{name}: finite");
    assert_eq!(h.shared.non_finite_samples(), 0);
    left
}

/// Zero crossings per second, halved: the frequency of a clean tone.
fn crossing_hz(x: &[f32]) -> f32 {
    let crossings = x
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    crossings as f32 * SR as f32 / (2.0 * x.len() as f32)
}

#[test]
fn the_kick_is_low_and_the_hats_are_high() {
    let kick = render_hits("Kick", 1);
    // After the pitch sweep and the noise click: the 50 Hz body.
    let body = crossing_hz(&kick[SECOND / 10..SECOND * 3 / 10]);
    assert!((45.0..60.0).contains(&body), "kick body {body} Hz");
    for name in ["Closed Hat", "Open Hat"] {
        let hz = crossing_hz(&render_hits(name, 1)[..SECOND / 20]);
        assert!(hz > 4000.0, "{name}: {hz} Hz");
    }
}

#[test]
fn drum_presets_stay_audible_and_below_minus_6_dbfs() {
    // Several hits each: the noise differs from hit to hit.
    for name in ["Kick", "Snare", "Closed Hat", "Open Hat"] {
        for hit in render_hits(name, 8).chunks(SECOND) {
            let peak = hit.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!((0.05..0.5).contains(&peak), "{name}: peak {peak}");
        }
    }
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Seconds until a hit stays more than 40 dB below its peak.
fn minus_40_db_s(x: &[f32]) -> f32 {
    let floor = peak(x) / 100.0;
    let last = x.iter().rposition(|v| v.abs() >= floor).expect("sounds");
    last as f32 / SR as f32
}

#[test]
fn drum_presets_are_one_voice_one_shots() {
    let factory = presets::factory();
    for name in ["Kick", "Snare", "Closed Hat", "Open Hat"] {
        let p = factory.iter().find(|p| p.name == name).expect(name);
        assert_eq!((p.voices, p.amp_env.sustain), (1, 0.0), "{name}");
        let ratio = p.amp_env.release_s / p.amp_env.decay_s;
        assert!((ratio - 1.25).abs() < 0.02, "{name}: {ratio}");
    }
}

#[test]
fn the_open_hat_rings_longer_than_the_closed_one() {
    let [closed, open] =
        ["Closed Hat", "Open Hat"].map(|name| minus_40_db_s(&render_hits(name, 1)));
    assert!(open > 3.0 * closed, "closed {closed} s, open {open} s");
}

/// The part of a hit between two times, in milliseconds after it is first
/// heard (the limiter delays it).
fn between(x: &[f32], from_ms: usize, to_ms: usize) -> &[f32] {
    let onset = x.iter().position(|v| v.abs() > 1e-4).expect("sounds");
    &x[onset..][from_ms * SECOND / 1000..to_ms * SECOND / 1000]
}

/// Mean second difference: large for noise, near zero for a low tone.
fn roughness(x: &[f32]) -> f32 {
    let sum: f32 = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).sum();
    sum / x.len() as f32
}

#[test]
fn the_kick_clicks_and_sweeps_and_the_snare_is_a_tone_then_noise() {
    let kick = render_hits("Kick", 1);
    let click = roughness(between(&kick, 0, 5));
    let after = roughness(between(&kick, 10, 15));
    assert!(click > 4.5 * after, "kick click {click}, after it {after}");
    let sweep = crossing_hz(between(&kick, 0, 20));
    assert!((90.0..300.0).contains(&sweep), "kick sweep {sweep} Hz");

    let snare = render_hits("Snare", 1);
    let brightness =
        |x: &[f32]| roughness(x) / (x.iter().map(|v| v.abs()).sum::<f32>() / x.len() as f32);
    let body = brightness(between(&snare, 10, 60));
    let tail = brightness(between(&snare, 300, 400));
    assert!(tail > 1.3 * body, "snare body {body}, tail {tail}");
}
