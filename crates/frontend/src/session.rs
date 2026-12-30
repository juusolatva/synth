//! The start and the end of a session, the same for every frontend.

use std::io::Write;
use std::path::Path;

use app_core::{App, AudioBackend, Fallback, PresetConfig};

use crate::args::{self, Command, RunArgs};
use crate::{audio, autosave, devices, dirs, midi, plain};

/// The binary that runs: its name in messages and in the usage text.
#[derive(Debug, Clone, Copy)]
pub struct Program(pub &'static str);

impl Program {
    /// The arguments to run with; `None` when they asked for a listing, the
    /// version or the help, which is then printed. Bad arguments exit 2.
    #[must_use]
    pub fn parse_args(self) -> Option<RunArgs> {
        match args::parse(std::env::args().skip(1), audio_io::available_hosts) {
            Ok(Command::Run(args)) => Some(args),
            Ok(Command::ListDevices) => {
                devices::print_devices();
                None
            }
            Ok(Command::Version) => {
                println!("{}", args::version(self.0));
                None
            }
            Ok(Command::Help) => {
                print!("{}", args::usage(self.0));
                None
            }
            Err(msg) => {
                eprintln!("{}: {}\n\n{}", self.0, plain(&msg), args::usage(self.0));
                std::process::exit(2);
            }
        }
    }

    /// Says `text` on stderr. Not with `eprintln!`, which panics when the
    /// terminal is gone.
    pub fn complain(self, text: &str) {
        let _ = writeln!(std::io::stderr(), "{}: {}", self.0, plain(text));
    }

    /// Exits 1 saying why the song cannot be loaded, and where unsaved changes
    /// of it are.
    fn fail_to_load(self, path: &Path, why: &str) -> ! {
        self.complain(&format!("{}: {why}", path.display()));
        if let Some(file) = app_core::newest_recovery(path) {
            self.complain(&format!("its newest recovery file is {}", file.display()));
        }
        std::process::exit(1);
    }
}

/// The sound and MIDI devices the app is supervised against.
pub struct Devices {
    audio: Box<dyn AudioBackend>,
    midi: midi::MidiDevices,
}

impl std::fmt::Debug for Devices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Devices")
            .field("midi", &self.midi)
            .finish_non_exhaustive()
    }
}

impl Devices {
    /// Nothing is opened yet.
    #[must_use]
    pub fn new(args: &RunArgs) -> Self {
        Self {
            audio: make_backend(args),
            midi: midi::MidiDevices::default(),
        }
    }

    /// Reopens what was lost and attaches what appeared; once per frame.
    pub fn supervise(&mut self, app: &mut App) {
        app.supervise_audio(self.audio.as_mut());
        app.supervise_midi(&mut self.midi);
    }
}

/// The audio backend: the real device, or in debug builds the scripted null
/// device when `SYNTH_SMOKE_AUDIO_LOSS_MS` is set (scripts/smoke-tui.py
/// `--unplug`). Release builds ignore the variable.
fn make_backend(args: &RunArgs) -> Box<dyn AudioBackend> {
    #[cfg(debug_assertions)]
    if !args.no_audio
        && let Some(delay) = crate::null_audio::loss_delay_from_env()
    {
        return Box::new(crate::null_audio::NullBackend::new(delay));
    }
    Box::new(audio::CpalBackend::new(args.output.clone()))
}

/// The app on the song of `args`, with audio opened unless `--no-audio`. A
/// song that cannot be loaded ends the program, so call it before the terminal
/// or the window is set up.
#[must_use]
pub fn build_app(program: Program, args: &RunArgs, devices: &mut Devices) -> App {
    let song = match &args.song {
        Some(path) => match app_core::load_song(path) {
            Ok(song) => song,
            Err(e) => program.fail_to_load(path, &e),
        },
        None => app_core::default_song(),
    };
    let path = args.song.clone();
    let mut app = if args.no_audio {
        App::with_project(song, path)
    } else {
        match devices.audio.open(Fallback::Requested) {
            Ok(opened) => App::with_audio(song, path, opened.handle, opened.label),
            Err(e) => App::with_audio_error(song, path, e),
        }
    };
    if args.output.device.is_some() || args.output.host.is_some() {
        app.pin_output();
    }
    app
}

/// Turns on autosave, the user's presets and MIDI. The frontend sets up its
/// mouse next and calls [`App::check_recovery`] last: the messages of the
/// others would hide one of its own.
pub fn prepare(app: &mut App, args: &RunArgs) {
    app.init_autosave(autosave::config());
    app.init_presets(PresetConfig {
        dir: dirs::config(),
    });
    app.init_midi(!args.no_midi);
}

/// The end of a session: waits for the last write, calls `restore` to give the
/// screen back, then says what was lost and waits for a cancelled export.
pub fn finish(program: Program, app: &mut App, restore: impl FnOnce()) {
    let lost = app.finish_autosave(autosave::LAST_WRITE_TIMEOUT);
    restore();
    if let Some(why) = lost {
        program.complain(&why);
    }
    app.join_export();
}
