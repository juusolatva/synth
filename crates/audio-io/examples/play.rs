//! Plays a song through the real output device, with the sequencer, loop and
//! transport of the engine.
//!
//!   cargo run --release -p audio-io --example play -- [SONG.song.ron] [--loop]
//!       [--host NAME] [--device ID] [--buffer FRAMES] [--list]
//!
//! Without a song it plays the embedded demo, once: it stops 2 s after the song
//! end. With `--loop` it plays the song's loop region until you press Ctrl-C.
//! Until M8 only the track in slot 0 sounds. The terminal is not put in raw
//! mode, so Ctrl-C works as usual. A status line shows the position
//! (bar.beat.tick), the audio callback load and the xrun count.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audio_io::{OutputOptions, list_devices, open};
use engine::offline::slot0_patch;
use engine::{Command, Event, PatchSwap, TransportCmd};
use project::compile::compile_all;
use project::timing::{PPQ, Tick, bar_ticks};

/// How long to keep playing after the song end, for the last notes to ring out.
const TAIL: Duration = Duration::from_secs(2);

/// Status line and housekeeping interval.
const TICK: Duration = Duration::from_millis(100);

/// `bar.beat.tick`, all counted from 1 except the tick. Negative positions
/// (a count-in) show as bar 1.
fn bar_beat_tick(ticks: Tick, signature: (u8, u8)) -> String {
    let ticks = ticks.max(0);
    let bar = bar_ticks(signature.0, signature.1).max(1);
    let beat = (PPQ * 4 / i64::from(signature.1.max(1))).max(1);
    format!(
        "{}.{}.{:03}",
        ticks / bar + 1,
        ticks % bar / beat + 1,
        ticks % beat
    )
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut opts = OutputOptions::default();
    let mut song_path: Option<PathBuf> = None;
    let mut looping = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--loop" => looping = true,
            "--host" => opts.host = Some(value()?),
            "--device" => opts.device = Some(value()?),
            "--buffer" => opts.buffer_frames = Some(value()?.parse()?),
            "--list" => {
                list_devices().iter().for_each(|l| println!("{l}"));
                return Ok(());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown argument {other}").into());
            }
            _ if song_path.is_none() => song_path = Some(PathBuf::from(arg)),
            _ => return Err("only one song file can be played".into()),
        }
    }
    let project = match &song_path {
        Some(path) => project::load_project(path)?,
        None => project::demo::demo_song(),
    };
    if looping && project.loop_region.is_none() {
        return Err("--loop needs a song with a loop region".into());
    }

    let (output, mut handle) = open(&opts).map_err(|e| format!("cannot open audio output: {e}"))?;
    println!("stream: {}", output.info());
    let rate = handle.sample_rate();
    let mut score = compile_all(&project, rate);
    let song_end = score.song_end;
    let start_tick = match project.loop_region {
        Some(l) if looping => l.start,
        _ => 0,
    };
    if !looping {
        // A plain playthrough ignores the loop.
        score.loop_region = None;
    }

    let mut send = |cmd: Command| {
        handle
            .send(cmd)
            .map_err(|_| "the engine command queue is full")
    };
    send(Command::SetPatch(Box::new(PatchSwap {
        track: engine::INSTRUMENT_TRACK,
        patch: slot0_patch(&project),
    })))?;
    send(Command::SetScore(Arc::new(score)))?;
    send(Command::Transport(TransportCmd::Seek(start_tick)))?;
    send(Command::Transport(TransportCmd::Play))?;

    let title = if project.meta.title.is_empty() {
        "untitled"
    } else {
        &project.meta.title
    };
    println!(
        "playing {title}{}",
        if looping {
            " (loop, Ctrl-C to stop)"
        } else {
            ""
        }
    );
    let _ = handle.shared.take_cpu_load();
    let (mut max_cpu, mut loops) = (0.0f32, 0u32);
    let mut ended: Option<Instant> = None;
    loop {
        std::thread::sleep(TICK);
        handle.collect_garbage();
        while let Some(event) = handle.poll_event() {
            if event == Event::LoopWrapped {
                loops += 1;
            }
        }
        let s = &handle.shared;
        max_cpu = max_cpu.max(s.take_cpu_load());
        let ticks = s.playhead_ticks();
        print!(
            "\r{}  cpu {:4.1}%  xruns {}  loops {}   ",
            bar_beat_tick(ticks, project.timing.time_signature),
            max_cpu * 100.0,
            s.xruns(),
            loops
        );
        std::io::stdout().flush()?;
        if !looping && ticks >= song_end {
            let since = *ended.get_or_insert_with(Instant::now);
            if since.elapsed() >= TAIL {
                break;
            }
        }
    }
    println!();
    handle.send(Command::Transport(TransportCmd::Stop)).ok();
    std::thread::sleep(TICK);
    drop(output);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
