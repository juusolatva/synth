//! `synth-gui`, the graphical frontend (PLAN.md 6.8).

mod draw;
mod grid;
mod input;
mod shell;

use std::process::ExitCode;

use app_core::Action;
use eframe::egui::{ViewportBuilder, vec2};
use frontend::{Devices, Program, signals};

use shell::Shell;

const PROGRAM: Program = Program("synth-gui");
/// The first size of the window, in points: about 150 x 45 cells.
const WINDOW: (f32, f32) = (1200.0, 760.0);

fn main() -> ExitCode {
    let Some(args) = PROGRAM.parse_args() else {
        return ExitCode::SUCCESS;
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            PROGRAM.complain(&why);
            ExitCode::FAILURE
        }
    }
}

fn run(args: &frontend::args::RunArgs) -> Result<(), String> {
    let stop = signals::register_termination().map_err(|e| e.to_string())?;
    // Declared before the app and the window, so the stream is dropped last.
    let mut io = Devices::new(args);
    let mut app = frontend::build_app(PROGRAM, args, &mut io);
    frontend::prepare(&mut app, args);
    app.set_mouse(!args.no_mouse);
    app.set_key_releases(true);
    // The app starts on the Pattern screen, which is not drawn here yet.
    app.dispatch(Action::ScreenArrangement);
    app.check_recovery();
    let shell = Shell::new(&mut app, &mut io, stop);
    let result = eframe::run_native(
        PROGRAM.0,
        window_options(),
        Box::new(|cc| {
            draw::set_up(&cc.egui_ctx);
            Ok(Box::new(shell))
        }),
    );
    // A window that could not open or broke down: as a termination signal.
    if !app.should_quit() {
        app.terminate();
    }
    frontend::finish(PROGRAM, &mut app, || ());
    result.map_err(|e| format!("cannot show the window: {e}"))
}

fn window_options() -> eframe::NativeOptions {
    let viewport = ViewportBuilder::default()
        .with_title(PROGRAM.0)
        .with_app_id(PROGRAM.0)
        .with_inner_size(vec2(WINDOW.0, WINDOW.1));
    eframe::NativeOptions {
        viewport,
        // Ctrl-c is a key of the keymap, as in the terminal.
        clipboard_shortcuts: false,
        ..Default::default()
    }
}
