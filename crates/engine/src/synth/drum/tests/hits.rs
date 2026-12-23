//! How a hit plays: velocity, tune, note-off by velocity, voices and noise.

use super::*;

/// Zero crossings, which follow the pitch and the brightness.
fn crossings(x: &[f32]) -> usize {
    x.windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count()
}

fn hit(patch: SynthPatch, vel: u8) -> Vec<f32> {
    let mut kit = kit(&[(0, patch)]);
    run(&mut kit, &[NoteEvent::On { pitch: 36, vel }], 0.2)
}

#[test]
fn a_softer_hit_is_quieter_and_darker() {
    let mut loud = one_shot();
    loud.vel_sens = 1.0;
    assert!(peak(&hit(loud, 40)) < 0.5 * peak(&hit(loud, 127)));

    let mut bright = one_shot();
    bright.oscs[0].level = 0.0;
    bright.noise_level = 0.5;
    bright.vel_sens = 0.0;
    bright.filter.cutoff_hz = 300.0;
    bright.routing.vel_to_cutoff_oct = 4.0;
    let (soft, hard) = (hit(bright, 40), hit(bright, 127));
    assert!(crossings(&soft) * 2 < crossings(&hard));
}

#[test]
fn a_pad_plays_at_its_tune() {
    let [low, high] = [57, 69].map(|tune| {
        let config = PadConfig {
            note: 36,
            tune,
            choke: 0,
            patch: one_shot(),
        };
        let mut kit = DrumKit::new(SR, &[config]);
        crossings(&run(&mut kit, &[on(36)], 0.5)) as f32
    });
    assert!((high / low - 2.0).abs() < 0.05, "{low} and {high}");
}

#[test]
fn a_velocity_of_zero_releases_like_a_note_off() {
    let mut kit = kit(&[(0, SynthPatch::sine())]);
    run(&mut kit, &[on(36)], 0.1);
    run(&mut kit, &[NoteEvent::On { pitch: 36, vel: 0 }], 0.2);
    assert_eq!(kit.active_voices(), 0);
}

#[test]
fn a_hit_on_two_busy_voices_takes_the_oldest() {
    let mut kit = kit(&[(0, one_shot())]);
    for _ in 0..3 {
        run(&mut kit, &[on(36)], 0.001);
    }
    let ages: Vec<u64> = kit.pads[0].voices.iter().map(Voice::age).collect();
    assert_eq!(ages, [3, 2]);
}

#[test]
fn every_pad_voice_has_noise_of_its_own() {
    let mut noise = silent();
    noise.noise_level = 0.5;
    let pads = [(0, noise), (0, noise)];
    let first = |pitch| run(&mut kit(&pads), &[on(pitch)], 0.01);
    assert!(first(36) != first(37), "two pads");

    // The same pad twice, the second time on its other voice.
    let mut repeated = kit(&pads);
    let one = run(&mut repeated, &[on(36)], 0.001);
    run(&mut repeated, &[NoteEvent::AllOff], 0.05);
    repeated.pads[0].voices.swap(0, 1);
    let other = run(&mut repeated, &[on(36)], 0.001);
    assert!(one != other, "two voices of one pad");
}
