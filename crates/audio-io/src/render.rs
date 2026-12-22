//! The audio callback body: engine chunks and device channel mapping.

use cpal::{FromSample, SampleFormat, SizedSample};
use engine::Engine;

/// Largest chunk handed to the engine at once. Longer device buffers are
/// processed in several chunks, so the scratch buffer is allocated only once.
pub(crate) const MAX_CHUNK_FRAMES: usize = 4096;

/// Fills one device buffer: runs the engine in chunks of at most
/// [`MAX_CHUNK_FRAMES`] frames and maps each to the device channels. Returns
/// the number of whole frames written. `scratch` holds `MAX_CHUNK_FRAMES * 2`
/// samples.
pub(crate) fn render_callback<T: SizedSample + FromSample<f32>>(
    engine: &mut Engine,
    scratch: &mut [f32],
    data: &mut [T],
    channels: usize,
) -> usize {
    for chunk in data.chunks_mut(MAX_CHUNK_FRAMES * channels) {
        let n = chunk.len() / channels;
        let stereo = &mut scratch[..n * 2];
        engine.process(stereo);
        write_frames(chunk, stereo, channels);
    }
    data.len() / channels
}

/// Largest sample that still fits a 24-bit device format. dasp converts
/// `+1.0` to `+2^23`, one above `I24::MAX`, which the device reads as
/// full-scale negative.
const I24_CEILING: f32 = 1.0 - 1.0 / 8_388_608.0;

/// The largest value to hand to `from_sample` for `T`: finite for 24-bit
/// formats, unbounded for the rest (which saturate or are floats).
fn sample_ceiling<T: SizedSample>() -> f32 {
    match T::FORMAT {
        SampleFormat::I24 | SampleFormat::U24 => I24_CEILING,
        _ => f32::INFINITY,
    }
}

/// Writes interleaved stereo `src` into a device buffer with `channels`
/// channels: mono gets the average, stereo is copied, extra channels are silent.
fn write_frames<T: SizedSample + FromSample<f32>>(dst: &mut [T], src: &[f32], channels: usize) {
    let silence = T::from_sample(0.0f32);
    let ceiling = sample_ceiling::<T>();
    // `if` rather than `min`, so a NaN passes through unchanged.
    let conv = |s: f32| T::from_sample(if s > ceiling { ceiling } else { s });
    for (out, lr) in dst.chunks_exact_mut(channels).zip(src.as_chunks::<2>().0) {
        match out {
            [mono] => *mono = conv(0.5 * (lr[0] + lr[1])),
            [l, r, rest @ ..] => {
                *l = conv(lr[0]);
                *r = conv(lr[1]);
                rest.fill(silence);
            }
            [] => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::I24;
    use engine::EngineConfig;

    #[test]
    fn channel_mapping() {
        let src = [0.5f32, -0.25, 1.0, 0.0];
        let mut mono = [0.0f32; 2];
        write_frames(&mut mono, &src, 1);
        assert_eq!(mono, [0.125, 0.5]);

        let mut stereo = [0.0f32; 4];
        write_frames(&mut stereo, &src, 2);
        assert_eq!(stereo, src);

        let mut quad = [9.0f32; 8];
        write_frames(&mut quad, &src, 4);
        assert_eq!(quad, [0.5, -0.25, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn integer_formats_convert_full_scale() {
        let src = [1.0f32, -1.0];
        let mut out = [0i16; 2];
        write_frames(&mut out, &src, 2);
        assert_eq!(out[0], i16::MAX);
        assert_eq!(out[1], i16::MIN);
    }

    #[test]
    fn i24_full_scale_does_not_wrap() {
        let src = [1.0f32, -1.0, 2.0, 0.0];
        let mut out = [I24::new(0).unwrap(); 4];
        write_frames(&mut out, &src, 2);
        assert_eq!(out[0].inner(), 8_388_607, "+1.0 must stay positive");
        assert_eq!(out[1].inner(), -8_388_608);
        assert_eq!(out[2].inner(), 8_388_607, "overshoot is clamped");
        assert_eq!(out[3].inner(), 0);
        let mut mono = [I24::new(0).unwrap(); 1];
        write_frames(&mut mono, &[1.0, 1.0], 1);
        assert_eq!(mono[0].inner(), 8_388_607);
    }

    #[test]
    fn float_formats_are_not_clamped() {
        let mut out = [0.0f32; 2];
        write_frames(&mut out, &[1.5, f32::NAN], 2);
        assert_eq!(out[0], 1.5);
        assert!(out[1].is_nan());
    }

    /// Runs `frames` frames through `render_callback` and through one big
    /// `process`, and compares them after the channel mapping.
    fn callback_matches_one_process(frames: usize, channels: usize) {
        let make = || {
            let (engine, mut handle) = Engine::new(EngineConfig {
                sample_rate: 48_000,
            });
            handle
                .send(engine::Command::NoteOn {
                    track: 0,
                    pitch: 60,
                    vel: 100,
                })
                .unwrap();
            (engine, handle)
        };
        let (mut a, _ha) = make();
        let mut scratch = vec![0.0f32; MAX_CHUNK_FRAMES * 2];
        let mut got = vec![9.0f32; frames * channels];
        let written = render_callback(&mut a, &mut scratch, &mut got, channels);
        assert_eq!(written, frames);

        let (mut b, _hb) = make();
        let mut stereo = vec![0.0f32; frames * 2];
        b.process(&mut stereo);
        let mut want = vec![9.0f32; frames * channels];
        write_frames(&mut want, &stereo, channels);
        if frames >= 4096 {
            assert!(got.iter().any(|s| s.abs() > 1e-4), "the note must sound");
        }
        assert_eq!(got, want, "{frames} frames, {channels} channels");
    }

    #[test]
    fn render_callback_handles_any_buffer_size_and_channel_count() {
        for channels in [1, 2, 6] {
            for frames in [1, 17, 4096, 4097, 9000] {
                callback_matches_one_process(frames, channels);
            }
        }
    }

    #[test]
    fn render_callback_ignores_a_trailing_partial_frame() {
        let (mut engine, _handle) = Engine::new(EngineConfig {
            sample_rate: 48_000,
        });
        let mut scratch = vec![0.0f32; MAX_CHUNK_FRAMES * 2];
        let mut data = vec![7.0f32; 6 * 3 + 2];
        assert_eq!(render_callback(&mut engine, &mut scratch, &mut data, 6), 3);
        assert_eq!(data[18..], [7.0, 7.0], "the partial frame is untouched");
    }
}
