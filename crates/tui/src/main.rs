//! `synth` terminal frontend.

mod input;
mod releases;
mod terminal;
mod ui;

use std::io::IsTerminal;
use std::time::{Duration, Instant};

use app_core::{App, Screen};
use frontend::{Devices, Program, signals};
use ratatui::crossterm::event::{self, Event};
use ratatui::layout::Rect;

const PROGRAM: Program = Program("synth");
/// Target frame interval (~60 fps, PLAN.md 6.2).
const FRAME: Duration = Duration::from_millis(16);

fn main() -> std::io::Result<()> {
    let Some(args) = PROGRAM.parse_args() else {
        return Ok(());
    };

    require_terminal();
    let stop = signals::register_termination()?;
    // The devices own the stream. They are created before the terminal and
    // declared first, so they are dropped last: the terminal is restored before
    // audio shuts down (PLAN.md 2.3). `--no-audio` keeps the stream unopened.
    let mut io = Devices::new(&args);
    let mut app = frontend::build_app(PROGRAM, &args, &mut io);
    frontend::prepare(&mut app, &args);
    let mouse = !args.no_mouse;
    app.init_mouse(mouse);
    // Last: the messages above would hide one of its own.
    app.check_recovery();
    let mut term = terminal::TerminalGuard::new(mouse)?;
    let result = run(&mut app, &mut io, &mut term, &stop);
    // The last write is waited for before the terminal is given back, a
    // cancelled export after.
    frontend::finish(PROGRAM, &mut app, || drop(term));
    result
}

/// Exits 1 with a message unless stdin and stdout are terminals. Runs before
/// audio is opened.
fn require_terminal() {
    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        eprintln!("synth: needs an interactive terminal (stdin and stdout must be a tty)");
        std::process::exit(1);
    }
}

/// Whether the debug-only smoke panic fires after this frame: any non-empty
/// value panics after the first draw; `instrument`, `arrangement` and `mixer`
/// wait for that screen to be drawn.
fn smoke_panic_due(mode: Option<&str>, screen: Screen) -> bool {
    match mode {
        None => false,
        Some("instrument") => screen == Screen::Instrument,
        Some("arrangement") => screen == Screen::Arrangement,
        Some("mixer") => screen == Screen::Mixer,
        Some(_) => true,
    }
}

/// Hands one native event to the app: a key with its phase, a mouse event as
/// a pointer, a lost focus as a release of every note. Anything else is
/// dropped.
fn dispatch_event(app: &mut App, event: &Event, now_ms: u64) {
    if let Some(input) = input::map_event(event) {
        app.set_now_ms(now_ms);
        app.dispatch_input(input);
    } else if *event == Event::FocusLost {
        app.release_keys();
    } else if let Event::Mouse(mouse) = event
        && let Some(pointer) = input::map_mouse(mouse)
    {
        app.set_now_ms(now_ms);
        app.dispatch_pointer(pointer);
    }
}

/// Debug builds only: lets scripts/smoke-tui.py check that a panic still
/// restores the terminal. Release builds ignore the variable.
fn smoke_panic_mode() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("SYNTH_SMOKE_PANIC").ok()
    } else {
        None
    }
}

/// Runs until quit or a termination signal. A signal, or a loop that failed,
/// takes the `Ctrl-c` path: unsaved changes go to the recovery file, and the
/// engine gets its Panic before the guards and the backend drop.
fn run(
    app: &mut App,
    io: &mut Devices,
    term: &mut terminal::TerminalGuard,
    stop: &signals::StopFlag,
) -> std::io::Result<()> {
    let result = run_loop(app, io, term, stop);
    // A closed terminal often fails the loop before the signal is seen.
    if stop.is_set() || result.is_err() {
        app.terminate();
    }
    result
}

fn run_loop(
    app: &mut App,
    io: &mut Devices,
    term: &mut terminal::TerminalGuard,
    stop: &signals::StopFlag,
) -> std::io::Result<()> {
    let smoke_panic = smoke_panic_mode();
    let mut next_frame = Instant::now();
    let start = Instant::now();
    let elapsed_ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    // A termination signal leaves the loop like a quit: the guards drop in order.
    while !app.should_quit() && !stop.is_set() {
        let size = term.terminal().size()?;
        app.set_viewport(ui::viewport(Rect::new(0, 0, size.width, size.height)));
        let view = app.view();
        term.terminal().draw(|frame| ui::draw(frame, &view))?;
        assert!(
            !smoke_panic_due(smoke_panic.as_deref(), view.screen),
            "SYNTH_SMOKE_PANIC: intentional panic"
        );
        next_frame += FRAME;
        // Drain input until the frame deadline. Live notes are dispatched here,
        // at input time, so key-to-sound latency does not depend on fps.
        loop {
            let timeout = next_frame.saturating_duration_since(Instant::now());
            if !event::poll(timeout)? {
                break;
            }
            dispatch_event(app, &event::read()?, elapsed_ms());
            // At once: the next key must be read as the app now expects it.
            releases::sync(app, term, &elapsed_ms)?;
            if app.should_quit() {
                return Ok(());
            }
            // Don't let a flood of input events starve the next frame.
            if Instant::now() >= next_frame {
                break;
            }
        }
        // Mouse capture follows `:mouse` (and a cancelled start).
        if app.mouse_enabled() != term.mouse() {
            term.set_mouse(app.mouse_enabled())?;
        }
        // After a stall, don't try to catch up on missed frames.
        next_frame = next_frame.max(Instant::now());
        app.tick(elapsed_ms());
        io.supervise(app);
        releases::sync(app, term, &elapsed_ms)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_panic_modes() {
        assert!(!smoke_panic_due(None, Screen::Instrument));
        assert!(smoke_panic_due(Some("1"), Screen::Pattern));
        assert!(!smoke_panic_due(Some("instrument"), Screen::Pattern));
        assert!(smoke_panic_due(Some("instrument"), Screen::Instrument));
        assert!(!smoke_panic_due(Some("arrangement"), Screen::Pattern));
        assert!(smoke_panic_due(Some("arrangement"), Screen::Arrangement));
        assert!(smoke_panic_due(Some("mixer"), Screen::Mixer));
        assert!(!smoke_panic_due(Some("mixer"), Screen::Pattern));
    }
}
