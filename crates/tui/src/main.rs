//! `synth` terminal frontend.

mod args;
mod input;
mod terminal;
mod ui;

use std::time::{Duration, Instant};

use app_core::App;
use ratatui::crossterm::event;

/// Target frame interval (~60 fps, PLAN.md 6.2).
const FRAME: Duration = Duration::from_millis(16);

fn main() -> std::io::Result<()> {
    let args = match args::parse(std::env::args().skip(1)) {
        Ok(args::Command::Run(args)) => args,
        Ok(args::Command::ListDevices) => {
            audio_io::list_devices()
                .iter()
                .for_each(|l| println!("{l}"));
            return Ok(());
        }
        Ok(args::Command::Help) => {
            print!("{}", args::USAGE);
            return Ok(());
        }
        Err(msg) => {
            eprintln!("synth: {msg}\n\n{}", args::USAGE);
            std::process::exit(2);
        }
    };

    // The stream is created before the terminal and declared first, so it is
    // dropped last: the terminal is restored before audio shuts down (PLAN.md 2.3).
    let (_audio, mut app) = if args.no_audio {
        (None, App::new())
    } else {
        match audio_io::open(&args.output) {
            Ok((output, handle)) => {
                let device = output.info().to_string();
                (Some(output), App::with_audio(handle, device))
            }
            Err(e) => (None, App::with_audio_error(e.to_string())),
        }
    };
    let mut term = terminal::TerminalGuard::new();
    run(&mut app, &mut term)
}

fn run(app: &mut App, term: &mut terminal::TerminalGuard) -> std::io::Result<()> {
    // Debug builds only: lets scripts/smoke-tui.py check that a panic still
    // restores the terminal. Release builds ignore the variable.
    let smoke_panic = cfg!(debug_assertions) && std::env::var_os("SYNTH_SMOKE_PANIC").is_some();
    let mut next_frame = Instant::now();
    let mut last_tick = Instant::now();
    while !app.should_quit() {
        term.terminal().draw(|frame| ui::draw(frame, &app.view()))?;
        assert!(!smoke_panic, "SYNTH_SMOKE_PANIC: intentional panic");
        next_frame += FRAME;
        // Drain input until the frame deadline. Live notes are dispatched here,
        // at input time, so key-to-sound latency does not depend on fps.
        loop {
            let timeout = next_frame.saturating_duration_since(Instant::now());
            if !event::poll(timeout)? {
                break;
            }
            if let Some(action) = input::map_event(&event::read()?) {
                app.dispatch(action);
            }
            if app.should_quit() {
                return Ok(());
            }
            // Don't let a flood of input events starve the next frame.
            if Instant::now() >= next_frame {
                break;
            }
        }
        // After a stall, don't try to catch up on missed frames.
        next_frame = next_frame.max(Instant::now());
        let now = Instant::now();
        app.tick(now.duration_since(last_tick).as_secs_f32());
        last_tick = now;
    }
    Ok(())
}
