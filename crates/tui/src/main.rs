//! `synth` terminal frontend.

mod args;
mod audio;
mod autosave;
mod devices;
mod dirs;
mod input;
mod midi;
#[cfg(debug_assertions)]
mod null_audio;
mod plain;
mod releases;
mod signals;
mod terminal;
mod ui;

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use app_core::{App, AudioBackend, Fallback, PresetConfig, Screen};
use ratatui::crossterm::event::{self, Event};
use ratatui::layout::Rect;

use plain::plain;

/// Target frame interval (~60 fps, PLAN.md 6.2).
const FRAME: Duration = Duration::from_millis(16);

fn main() -> std::io::Result<()> {
    let args = match args::parse(std::env::args().skip(1), audio_io::available_hosts) {
        Ok(args::Command::Run(args)) => args,
        Ok(args::Command::ListDevices) => {
            devices::print_devices();
            return Ok(());
        }
        Ok(args::Command::Help) => {
            print!("{}", args::USAGE);
            return Ok(());
        }
        Err(msg) => {
            eprintln!("synth: {}\n\n{}", plain(&msg), args::USAGE);
            std::process::exit(2);
        }
    };

    require_terminal();
    let stop = signals::register_termination()?;
    // The backend owns the stream. It is created before the terminal and
    // declared first, so it is dropped last: the terminal is restored before
    // audio shuts down (PLAN.md 2.3). `--no-audio` keeps it unopened.
    let mut io = Devices {
        audio: make_backend(&args),
        midi: midi::TuiMidi::default(),
    };
    let mut app = build_app(&args, io.audio.as_mut());
    app.init_autosave(autosave::config());
    app.init_presets(PresetConfig {
        dir: dirs::config(),
    });
    app.init_midi(!args.no_midi);
    let mouse = !args.no_mouse;
    app.init_mouse(mouse);
    // Last: the messages above would hide one of its own.
    app.check_recovery();
    let mut term = terminal::TerminalGuard::new(mouse)?;
    let result = run(&mut app, &mut io, &mut term, &stop);
    // The last write is waited for before the terminal is given back.
    let lost = app.finish_autosave(autosave::LAST_WRITE_TIMEOUT);
    // A cancelled export is waited for with the terminal already given back.
    drop(term);
    if let Some(why) = lost {
        // Not `eprintln!`, which panics when the terminal is gone.
        let _ = writeln!(std::io::stderr(), "synth: {}", plain(&why));
    }
    app.join_export();
    result
}

/// The sound and MIDI devices the app is supervised against.
struct Devices {
    audio: Box<dyn AudioBackend>,
    midi: midi::TuiMidi,
}

/// The app on the song of `args`, with audio opened unless `--no-audio`. A
/// song that cannot be loaded is reported before the terminal is set up.
fn build_app(args: &args::RunArgs, backend: &mut dyn AudioBackend) -> App {
    let song = match &args.song {
        Some(path) => match app_core::load_song(path) {
            Ok(song) => song,
            Err(e) => fail_to_load(path, &e),
        },
        None => app_core::default_song(),
    };
    let path = args.song.clone();
    let mut app = if args.no_audio {
        App::with_project(song, path)
    } else {
        match backend.open(Fallback::Requested) {
            Ok(opened) => App::with_audio(song, path, opened.handle, opened.label),
            Err(e) => App::with_audio_error(song, path, e),
        }
    };
    if args.output.device.is_some() || args.output.host.is_some() {
        app.pin_output();
    }
    app
}

/// Exits 1 saying why the song cannot be loaded, and where unsaved changes of
/// it are.
fn fail_to_load(path: &Path, why: &str) -> ! {
    eprintln!("synth: {}", plain(&format!("{}: {why}", path.display())));
    if let Some(file) = app_core::newest_recovery(path) {
        let file = plain(&file.display().to_string());
        eprintln!("synth: its newest recovery file is {file}");
    }
    std::process::exit(1);
}

/// Exits 1 with a message unless stdin and stdout are terminals. Runs before
/// audio is opened.
fn require_terminal() {
    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        eprintln!("synth: needs an interactive terminal (stdin and stdout must be a tty)");
        std::process::exit(1);
    }
}

/// The audio backend: the real device, or in debug builds the scripted null
/// device when `SYNTH_SMOKE_AUDIO_LOSS_MS` is set (scripts/smoke-tui.py
/// `--unplug`). Release builds ignore the variable.
fn make_backend(args: &args::RunArgs) -> Box<dyn AudioBackend> {
    #[cfg(debug_assertions)]
    if !args.no_audio
        && let Some(delay) = null_audio::loss_delay_from_env()
    {
        return Box::new(null_audio::NullBackend::new(delay));
    }
    Box::new(audio::CpalBackend::new(args.output.clone()))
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
        app.supervise_audio(io.audio.as_mut());
        app.supervise_midi(&mut io.midi);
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
