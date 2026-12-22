//! Plays a short arpeggio through the engine and the real output device, then
//! prints what the stream did.
//!
//!   cargo run -p audio-io --example beep -- [--gain-db DB] [--seconds S]
//!       [--host NAME] [--device ID] [--buffer FRAMES] [--list]

use std::time::{Duration, Instant};

use audio_io::{OutputOptions, list_devices, open};
use engine::Command;
use project::ids::{ParamId, strip};

/// Longest `--seconds` accepted (an hour; `Duration` would panic far later).
const MAX_SECONDS: f32 = 3600.0;

/// A finite number within `range`, or a message naming the option.
fn checked(name: &str, value: f32, range: std::ops::RangeInclusive<f32>) -> Result<f32, String> {
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(format!(
            "{name} must be between {} and {}, got {value}",
            range.start(),
            range.end()
        ))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut opts = OutputOptions::default();
    let mut gain_db = -12.0f32;
    let mut seconds = 2.0f32;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--gain-db" => gain_db = checked("--gain-db", value()?.parse()?, -120.0..=12.0)?,
            "--seconds" => seconds = checked("--seconds", value()?.parse()?, 0.0..=MAX_SECONDS)?,
            "--host" => opts.host = Some(value()?),
            "--device" => opts.device = Some(value()?),
            "--buffer" => opts.buffer_frames = Some(value()?.parse()?),
            "--list" => {
                list_devices().iter().for_each(|l| println!("{l}"));
                return Ok(());
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }

    let (output, mut handle) = open(&opts)?;
    println!("stream: {}", output.info());
    handle
        .send(Command::SetParam {
            id: ParamId::master(strip::FADER_DB),
            value: gain_db,
        })
        .ok();
    // Let the fader settle before the first note, and ignore start-up callbacks
    // (cold caches, first page faults) in the CPU figure.
    std::thread::sleep(Duration::from_millis(150));
    let warmup_cpu = handle.shared.take_cpu_load();
    let _ = handle.shared.take_master_peak();

    let notes = [57u8, 60, 64, 69, 72, 76, 81];
    let start = Instant::now();
    let total = Duration::from_secs_f32(seconds);
    let mut i = 0;
    while start.elapsed() < total {
        handle
            .send(Command::NoteOn {
                track: 0,
                pitch: notes[i % notes.len()],
                vel: 110,
            })
            .ok();
        i += 1;
        std::thread::sleep(Duration::from_millis(180));
    }
    handle.send(Command::Panic).ok();
    std::thread::sleep(Duration::from_millis(100));

    let s = &handle.shared;
    let elapsed = start.elapsed().as_secs_f64();
    println!(
        "rendered {} frames in {:.2} s ({:.0} frames/s), peak {:.1} dBFS, max cpu {:.1}% (start-up {:.1}%), xruns {}, stream error {:?}",
        s.frames_rendered(),
        elapsed,
        s.frames_rendered() as f64 / elapsed,
        dsp::db::gain_to_db(s.take_master_peak()),
        s.take_cpu_load() * 100.0,
        warmup_cpu * 100.0,
        s.xruns(),
        s.stream_error(),
    );
    drop(output);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_rejects_nan_infinite_and_out_of_range() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 1e9] {
            assert!(
                checked("--seconds", bad, 0.0..=MAX_SECONDS).is_err(),
                "{bad}"
            );
        }
        assert_eq!(checked("--seconds", 2.0, 0.0..=MAX_SECONDS), Ok(2.0));
        let err = checked("--gain-db", 99.0, -120.0..=12.0).unwrap_err();
        assert!(err.contains("--gain-db"), "{err}");
    }
}
