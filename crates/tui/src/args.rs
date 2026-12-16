//! Command-line arguments.

use audio_io::OutputOptions;

pub const USAGE: &str = "\
usage: synth [SONG.song.ron] [options]

  SONG.song.ron      the song to open (default: a new empty song)

  --host NAME        audio host: pipewire (default when available), alsa, jack
  --device ID        output device id (see --list-devices)
  --buffer FRAMES    requested device buffer size (default 256)
  --no-audio         run without opening an audio device
  --list-devices     list audio hosts and output devices, then exit
  -h, --help         show this help
";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunArgs {
    pub output: OutputOptions,
    pub no_audio: bool,
    /// The song to open; `None` starts a new one.
    pub song: Option<std::path::PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(RunArgs),
    ListDevices,
    Help,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut run = RunArgs::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--host" => run.output.host = Some(value()?),
            "--device" => run.output.device = Some(value()?),
            "--buffer" => {
                let v = value()?;
                let n: u32 = v
                    .parse()
                    .map_err(|_| format!("--buffer: not a number: {v}"))?;
                if n == 0 {
                    return Err("--buffer must be at least 1".into());
                }
                run.output.buffer_frames = Some(n);
            }
            "--no-audio" => run.no_audio = true,
            "--list-devices" => return Ok(Command::ListDevices),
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

    fn parse_strs(a: &[&str]) -> Result<Command, String> {
        parse(a.iter().map(|s| (*s).to_owned()))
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
    }

    #[test]
    fn errors() {
        assert!(
            parse_strs(&["--host"])
                .unwrap_err()
                .contains("needs a value")
        );
        assert!(parse_strs(&["--buffer", "abc"]).is_err());
        assert!(parse_strs(&["--buffer", "0"]).is_err());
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
}
