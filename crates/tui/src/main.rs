//! `synth` terminal frontend.

mod input;
mod terminal;
mod ui;

use std::time::{Duration, Instant};

use app_core::App;
use ratatui::crossterm::event;

/// Target frame interval (~60 fps, PLAN.md 6.2).
const FRAME: Duration = Duration::from_millis(16);

fn main() -> std::io::Result<()> {
    let mut term = terminal::TerminalGuard::new();
    let mut app = App::new();
    run(&mut app, &mut term)
    // `term` drops here and restores the terminal, also on the `?` error paths.
}

fn run(app: &mut App, term: &mut terminal::TerminalGuard) -> std::io::Result<()> {
    // Debug builds only: lets scripts/smoke-tui.py check that a panic still
    // restores the terminal. Release builds ignore the variable.
    let smoke_panic = cfg!(debug_assertions) && std::env::var_os("SYNTH_SMOKE_PANIC").is_some();
    let mut next_frame = Instant::now();
    while !app.should_quit() {
        term.terminal().draw(|frame| ui::draw(frame, &app.view()))?;
        assert!(!smoke_panic, "SYNTH_SMOKE_PANIC: intentional panic");
        next_frame += FRAME;
        // Drain input until the frame deadline. Live notes (later) are
        // dispatched here, at input time, so latency does not depend on fps.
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
        app.tick();
    }
    Ok(())
}
