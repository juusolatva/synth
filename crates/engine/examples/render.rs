//! Renders a song to a WAV file with the same engine as live playback.
//!
//!   cargo run --release -p engine --example render -- [SONG.song.ron] [-o OUT.wav]
//!       [--rate N] [--depth f32|16|24] [--range song|loop] [--tail-s S]
//!
//! Without a song it renders the embedded demo; the default output is
//! `demo.wav` in the current directory. Repeated renders are bit-identical. An
//! existing file is replaced only by a complete render.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use engine::offline::{BitDepth, RenderOptions, RenderRange, render_project_to_wav};

struct Args {
    song: Option<PathBuf>,
    out: PathBuf,
    opts: RenderOptions,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        song: None,
        out: PathBuf::from("demo.wav"),
        opts: RenderOptions::default(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "-o" | "--out" => args.out = PathBuf::from(value()?),
            "--rate" => {
                args.opts.sample_rate = value()?.parse().map_err(|e| format!("--rate: {e}"))?;
            }
            "--depth" => {
                args.opts.depth = match value()?.as_str() {
                    "f32" => BitDepth::F32,
                    "16" => BitDepth::I16,
                    "24" => BitDepth::I24,
                    other => return Err(format!("--depth must be f32, 16 or 24, not {other}")),
                };
            }
            "--range" => {
                args.opts.range = match value()?.as_str() {
                    "song" => RenderRange::Song,
                    "loop" => RenderRange::Loop,
                    other => return Err(format!("--range must be song or loop, not {other}")),
                };
            }
            "--tail-s" => {
                args.opts.max_tail_s = value()?.parse().map_err(|e| format!("--tail-s: {e}"))?;
            }
            "-h" | "--help" => {
                return Err(
                    "usage: render [SONG.song.ron] [-o OUT.wav] [--rate N] [--depth f32|16|24] \
                     [--range song|loop] [--tail-s S]"
                        .into(),
                );
            }
            other if other.starts_with('-') => return Err(format!("unknown argument {other}")),
            _ if args.song.is_none() => args.song = Some(PathBuf::from(arg)),
            _ => return Err("only one song file can be rendered".into()),
        }
    }
    Ok(args)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args()?;
    let (project, name) = match &args.song {
        Some(path) => (project::load_project(path)?, path.display().to_string()),
        None => (project::demo::demo_song(), "the embedded demo".to_owned()),
    };
    println!("rendering {name} to {}", args.out.display());

    let progress = Arc::new(AtomicU32::new(0));
    let worker = {
        let progress = Arc::clone(&progress);
        let out = args.out.clone();
        let opts = args.opts;
        std::thread::spawn(move || render_project_to_wav(&project, &opts, &out, Some(&progress)))
    };
    let start = Instant::now();
    while !worker.is_finished() {
        eprint!(
            "\r{:5.1}%",
            f64::from(progress.load(Ordering::Relaxed)) / 10.0
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("\r100.0%");
    let stats = worker.join().map_err(|_| "the render thread panicked")??;
    let elapsed = start.elapsed().as_secs_f64();

    let seconds = stats.frames as f64 / f64::from(args.opts.sample_rate);
    println!(
        "{seconds:.2} s ({} frames, {:.2} s tail) at {} Hz, peak {:.1} dBFS",
        stats.frames,
        stats.tail_frames as f64 / f64::from(args.opts.sample_rate),
        args.opts.sample_rate,
        stats.peak_dbfs(),
    );
    if stats.tail_capped {
        println!("the tail was cut at {} s", args.opts.max_tail_s);
    }
    println!(
        "rendered in {elapsed:.2} s ({:.0}x real time); non-finite samples {}, limiter overshoots {}, dropped notes {}",
        seconds / elapsed.max(1e-9),
        stats.non_finite_samples,
        stats.limiter_overshoots,
        stats.dropped_notes,
    );
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
