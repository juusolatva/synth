//! Command-line arguments.

use audio_io::OutputOptions;

const USAGE: &str = "\
usage: PROGRAM [SONG.song.ron] [options]

  SONG.song.ron      the song to open (default: a new empty song)

  --host NAME        audio host: pipewire (default when available), alsa, jack
  --device ID        output device id (see --list-devices)
  --buffer FRAMES    requested device buffer size, 16 to 8192 (default buffer 256)
  --no-audio         run without opening an audio device
  --no-mouse         start without capturing the mouse (:mouse on turns it on)
  --no-midi          start without opening MIDI devices (:midi on opens them)
  --list-devices     list audio hosts and output devices, then exit
  -V, --version      show the version
  -h, --help         show this help

Notes:
  PipeWire: the buffer is a request (node.latency = frames / rate); the
    callback size is not guaranteed.
  ALSA: the buffer is the period size (the device buffer is twice that); a
    value the device rejects falls back to its default. On Fedora the ALSA
    `default` device is held by PipeWire: use --host pipewire (the default when
    PipeWire is running) or pass an explicit --device id.
  If the device disappears, synth reconnects by itself; :audio-restart forces it.
    With --device or --host it only ever reconnects to that output; otherwise
    it may fall back to the default output after a few failed tries.
";

/// The help text of the binary `program`.
#[must_use]
pub fn usage(program: &str) -> String {
    USAGE.replacen("PROGRAM", program, 1)
}

/// The name and version of the binary `program`; every crate has the
/// workspace's version.
#[must_use]
pub fn version(program: &str) -> String {
    format!("{program} {}", env!("CARGO_PKG_VERSION"))
}

/// Smallest and largest `--buffer` value.
pub const BUFFER_RANGE: std::ops::RangeInclusive<u32> = 16..=8192;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunArgs {
    pub output: OutputOptions,
    pub no_audio: bool,
    /// Start with mouse capture off.
    pub no_mouse: bool,
    /// Start with MIDI input off.
    pub no_midi: bool,
    /// The song to open; `None` starts a new one.
    pub song: Option<std::path::PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(RunArgs),
    ListDevices,
    Version,
    Help,
}

/// Parses `--buffer`; the range is checked here, the device decides the rest.
fn parse_buffer(v: &str) -> Result<u32, String> {
    let n: u32 = v
        .parse()
        .map_err(|_| format!("--buffer: not a number: {v}"))?;
    if BUFFER_RANGE.contains(&n) {
        Ok(n)
    } else {
        Err(format!(
            "--buffer must be between {} and {} frames, got {n}",
            BUFFER_RANGE.start(),
            BUFFER_RANGE.end()
        ))
    }
}

/// Rejects a host name that no available host answers to (case-insensitive).
fn check_host(name: &str, hosts: &[String]) -> Result<(), String> {
    if hosts.iter().any(|h| h.eq_ignore_ascii_case(name)) {
        Ok(())
    } else {
        Err(format!(
            "--host: unknown host {name:?} (available: {})",
            hosts.join(", ")
        ))
    }
}

/// `hosts` supplies the available host names (injected so tests need no audio
/// system); it is called only when `--host` is given.
pub fn parse(
    args: impl IntoIterator<Item = String>,
    hosts: fn() -> Vec<String>,
) -> Result<Command, String> {
    let mut run = RunArgs::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--host" => {
                let name = value()?;
                check_host(&name, &hosts())?;
                run.output.host = Some(name);
            }
            "--device" => run.output.device = Some(value()?),
            "--buffer" => run.output.buffer_frames = Some(parse_buffer(&value()?)?),
            "--no-audio" => run.no_audio = true,
            "--no-mouse" => run.no_mouse = true,
            "--no-midi" => run.no_midi = true,
            "--list-devices" => return Ok(Command::ListDevices),
            "-V" | "--version" => return Ok(Command::Version),
            "-h" | "--help" => return Ok(Command::Help),
            other if other.starts_with('-') => return Err(format!("unknown argument: {other}")),
            path if run.song.is_none() => run.song = Some(path.into()),
            _ => return Err(format!("only one song can be opened: {arg}")),
        }
    }
    Ok(Command::Run(run))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_hosts() -> Vec<String> {
        vec!["pipewire".to_owned(), "alsa".to_owned()]
    }

    fn parse_strs(a: &[&str]) -> Result<Command, String> {
        parse(a.iter().map(|s| (*s).to_owned()), fake_hosts)
    }

    #[test]
    fn the_usage_names_the_program() {
        assert!(usage("synth-gui").starts_with("usage: synth-gui [SONG"));
        assert!(!usage("synth").contains("PROGRAM"));
    }

    #[test]
    fn the_version_names_the_program() {
        let line = version("synth-gui");
        assert_eq!(
            line.strip_prefix("synth-gui "),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert!(USAGE.contains("--version"));
    }

    #[test]
    fn defaults() {
        assert_eq!(parse_strs(&[]), Ok(Command::Run(RunArgs::default())));
    }

    #[test]
    fn all_options() {
        let Ok(Command::Run(r)) = parse_strs(&[
            "--host",
            "alsa",
            "--device",
            "alsa:pipewire",
            "--buffer",
            "512",
        ]) else {
            panic!()
        };
        assert_eq!(r.output.host.as_deref(), Some("alsa"));
        assert_eq!(r.output.device.as_deref(), Some("alsa:pipewire"));
        assert_eq!(r.output.buffer_frames, Some(512));
        assert!(!r.no_audio);
        assert_eq!(parse_strs(&["--list-devices"]), Ok(Command::ListDevices));
        assert_eq!(parse_strs(&["-h"]), Ok(Command::Help));
        assert_eq!(parse_strs(&["-V"]), Ok(Command::Version));
        assert_eq!(parse_strs(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn errors() {
        assert!(
            parse_strs(&["--host"])
                .unwrap_err()
                .contains("needs a value")
        );
        assert!(parse_strs(&["--buffer", "abc"]).is_err());
        assert!(parse_strs(&["--bogus"]).unwrap_err().contains("unknown"));
        assert!(parse_strs(&["a.song.ron", "b.song.ron"]).is_err());
    }

    #[test]
    fn song_path() {
        let Ok(Command::Run(r)) = parse_strs(&["--no-audio", "a.song.ron"]) else {
            panic!()
        };
        assert_eq!(r.song.as_deref(), Some(std::path::Path::new("a.song.ron")));
        assert!(r.no_audio);
    }

    #[test]
    fn no_mouse_flag() {
        let Ok(Command::Run(on)) = parse_strs(&[]) else {
            panic!()
        };
        assert!(!on.no_mouse);
        let Ok(Command::Run(off)) = parse_strs(&["--no-mouse", "a.song.ron"]) else {
            panic!()
        };
        assert!(off.no_mouse);
        assert!(USAGE.contains("--no-mouse"));
    }

    #[test]
    fn no_midi_flag() {
        let no_midi = |args: &[&str]| match parse_strs(args) {
            Ok(Command::Run(run)) => run.no_midi,
            other => panic!("{other:?}"),
        };
        assert!(!no_midi(&[]));
        assert!(no_midi(&["--no-midi"]));
        assert!(USAGE.contains("--no-midi"));
    }

    #[test]
    fn buffer_bounds() {
        let accepted = |n: &str| matches!(parse_strs(&["--buffer", n]), Ok(Command::Run(_)));
        let all = ["0", "15", "16", "8192", "8193", "9000"].map(accepted);
        assert_eq!(all, [false, false, true, true, false, false]);
        let msg = parse_strs(&["--buffer", "15"]).unwrap_err();
        assert!(msg.contains("16") && msg.contains("8192"), "{msg}");
    }

    #[test]
    fn buffer_defaults_to_the_audio_io_default() {
        let Ok(Command::Run(r)) = parse_strs(&[]) else {
            panic!()
        };
        assert_eq!(r.output.buffer_frames, None);
        assert_eq!(audio_io::DEFAULT_BUFFER_FRAMES, 256);
        assert!(USAGE.contains("default buffer 256"));
    }

    #[test]
    fn unknown_host_lists_the_available_ones() {
        let msg = parse_strs(&["--host", "oss"]).unwrap_err();
        assert!(
            msg.contains("oss") && msg.contains("pipewire, alsa"),
            "{msg}"
        );
        assert!(parse_strs(&["--host", "ALSA"]).is_ok());
    }
}
