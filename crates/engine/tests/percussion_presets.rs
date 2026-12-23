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
