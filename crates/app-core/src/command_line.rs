//! The `:` command line: parsing only. `App` runs the parsed command.

use project::model::PanLaw;

use crate::commands::{COMMANDS, names};
use crate::export::{self, ExportRequest};
use crate::mixer_sends::parse_pan_law;
use crate::piano::MAX_OCTAVE;
use crate::record_settings::{self, MetronomeMode};

/// A parsed command line.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandLine {
    /// `:q` (or `:q!` with `force`).
    Quit { force: bool },
    /// `:w`, `:w PATH`, or either with `!` (`force` overwrites another file).
    Write { path: Option<String>, force: bool },
    /// `:wq` / `:x`: save, then quit.
    WriteQuit,
    /// `:e [PATH]` (`:e!` with `force` discards unsaved changes).
    Edit { path: Option<String>, force: bool },
    /// `:new` (`:new!` with `force`): the default song.
    New { force: bool },
    /// `:bpm N`.
    Bpm(f32),
    /// `:bars N`: the edited pattern's length in bars.
    Bars(u32),
    /// `:gate [MS]`: the instrument audition's gate; `None` shows it.
    Gate(Option<u32>),
    /// `:track`: a new track with its own copy of the Init patch.
    Track,
    /// `:newpat [BARS]`: a new pattern and a clip of it at the arrangement cursor.
    NewPattern(Option<u32>),
    /// `:clone`: copies the edited pattern.
    ClonePattern,
    /// `:deltrack`: deletes the edited track.
    DeleteTrack,
    /// `:name TEXT`: renames the edited pattern.
    Name(String),
    /// `:trackname TEXT`: renames the edited track.
    TrackName(String),
    /// `:return [NAME]`: a new return with a reverb.
    Return(Option<String>),
    /// `:delreturn`: deletes the return under the Mixer cursor, else the last.
    DeleteReturn,
    /// `:returnname TEXT`: renames that return.
    ReturnName(String),
    /// `:panlaw 0|-3|-4.5|-6`.
    PanLaw(PanLaw),
    /// `:audio-restart` (or `:ar`): reopen the audio stream.
    AudioRestart,
    /// `:mouse [on|off]`: capture the mouse or give text selection back;
    /// `None` shows the state.
    Mouse(Option<bool>),
    /// `:octave [N]`: the octave of the piano's `a` key; `None` shows it.
    Octave(Option<u8>),
    /// `:midi [on|off]`: MIDI input; `None` lists the devices.
    Midi(Option<bool>),
    /// The settings of recording.
    Record(RecordCommand),
    /// `:export[!] [loop] [16|24|32] [44100|48000] [PATH]`.
    Export(ExportRequest),
    /// `:export-cancel`.
    ExportCancel,
}

/// A recording setting; `None` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordCommand {
    /// `:countin [N]`: bars of count-in.
    CountIn(Option<u8>),
    /// `:metronome [off|rec|on]`.
    Metronome(Option<MetronomeMode>),
    /// `:recq [on|off]`: snap note starts while recording.
    Quantize(Option<bool>),
    /// `:latency [MS|auto]`: how late keys are taken to be.
    Latency(Option<LatencySetting>),
}

/// What `:latency` sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LatencySetting {
    /// As the audio output reports it.
    Auto,
    Ms(u32),
}

/// Longest pattern `:bars` accepts.
pub const MAX_PATTERN_BARS: u32 = 64;

/// Parses the text after the `:`. `Ok(None)` for an empty line.
pub fn parse(line: &str) -> Result<Option<CommandLine>, String> {
    let line = line.trim();
    let (name, arg) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(n, a)| (n, a.trim()));
    let no_arg = |cmd| {
        if arg.is_empty() {
            Ok(Some(cmd))
        } else {
            Err(format!("{name} takes no argument"))
        }
    };
    let known = |&(usage, _): &(&str, _)| names(usage).any(|n| n == name);
    if !name.is_empty() && !COMMANDS.iter().any(known) {
        return Err(format!("Unknown command: {name}"));
    }
    match name {
        "" => Ok(None),
        "q" | "quit" => no_arg(CommandLine::Quit { force: false }),
        "q!" | "quit!" => no_arg(CommandLine::Quit { force: true }),
        "w" | "write" | "w!" | "write!" | "e" | "edit" | "e!" | "edit!" => {
            Ok(Some(parse_file_command(name, arg)))
        }
        "wq" | "x" => no_arg(CommandLine::WriteQuit),
        "new" => no_arg(CommandLine::New { force: false }),
        "new!" => no_arg(CommandLine::New { force: true }),
        "track" | "clone" | "deltrack" | "newpat" | "name" | "trackname" => {
            parse_song_command(name, arg)
        }
        "return" | "delreturn" | "returnname" | "panlaw" => parse_mixer_command(name, arg),
        "export" | "export!" => Ok(Some(CommandLine::Export(export::parse_request(
            name.ends_with('!'),
            arg,
        )))),
        "export-cancel" => no_arg(CommandLine::ExportCancel),
        "audio-restart" | "ar" => no_arg(CommandLine::AudioRestart),
        "mouse" => parse_switch(arg)
            .map(|on| Some(CommandLine::Mouse(on)))
            .ok_or_else(|| "usage: mouse [on|off]".to_owned()),
        "midi" => parse_switch(arg)
            .map(|on| Some(CommandLine::Midi(on)))
            .ok_or_else(|| "usage: midi [on|off]".to_owned()),
        "octave" => parse_octave(arg).map(|n| Some(CommandLine::Octave(n))),
        "countin" | "metronome" | "recq" | "latency" => {
            record_settings::parse_command(name, arg).map(|c| Some(CommandLine::Record(c)))
        }
        "gate" if arg.is_empty() => Ok(Some(CommandLine::Gate(None))),
        "gate" => arg
            .parse::<u32>()
            .map(|ms| Some(CommandLine::Gate(Some(ms))))
            .map_err(|_| "usage: gate [MS]".to_owned()),
        "bpm" => match arg.parse::<f32>() {
            Ok(bpm) if bpm.is_finite() => Ok(Some(CommandLine::Bpm(bpm))),
            _ => Err("usage: bpm NUMBER".to_owned()),
        },
        "bars" => parse_bars(arg, "bars N").map(|bars| Some(CommandLine::Bars(bars))),
        other => Err(format!("Unknown command: {other}")),
    }
}

/// The argument of `:mouse` and `:midi`: `on`, `off` or nothing.
pub(crate) fn parse_switch(arg: &str) -> Option<Option<bool>> {
    match arg {
        "" => Some(None),
        "on" => Some(Some(true)),
        "off" => Some(Some(false)),
        _ => None,
    }
}

/// The argument of `:octave`: 0 to [`MAX_OCTAVE`], or nothing.
fn parse_octave(arg: &str) -> Result<Option<u8>, String> {
    let usage = || format!("usage: octave [0-{MAX_OCTAVE}]");
    match arg.parse::<u8>() {
        _ if arg.is_empty() => Ok(None),
        Ok(n) if n <= MAX_OCTAVE => Ok(Some(n)),
        _ => Err(usage()),
    }
}

/// `:w` and `:e` with their optional path; a trailing `!` forces.
fn parse_file_command(name: &str, arg: &str) -> CommandLine {
    let path = (!arg.is_empty()).then(|| arg.to_owned());
    let force = name.ends_with('!');
    if name.starts_with('w') {
        CommandLine::Write { path, force }
    } else {
        CommandLine::Edit { path, force }
    }
}

/// The commands that build or rename tracks and patterns.
fn parse_song_command(name: &str, arg: &str) -> Result<Option<CommandLine>, String> {
    let text = |make: fn(String) -> CommandLine| match arg {
        "" => Err(format!("usage: {name} TEXT")),
        _ => Ok(Some(make(arg.to_owned()))),
    };
    let bare = |cmd| match arg {
        "" => Ok(Some(cmd)),
        _ => Err(format!("{name} takes no argument")),
    };
    match name {
        "track" => bare(CommandLine::Track),
        "clone" => bare(CommandLine::ClonePattern),
        "deltrack" => bare(CommandLine::DeleteTrack),
        "newpat" if arg.is_empty() => Ok(Some(CommandLine::NewPattern(None))),
        "newpat" => {
            parse_bars(arg, "newpat [BARS]").map(|b| Some(CommandLine::NewPattern(Some(b))))
        }
        "name" => text(CommandLine::Name),
        _ => text(CommandLine::TrackName),
    }
}

/// The commands of the Mixer: returns and the pan law.
fn parse_mixer_command(name: &str, arg: &str) -> Result<Option<CommandLine>, String> {
    let command = match name {
        "return" => CommandLine::Return((!arg.is_empty()).then(|| arg.to_owned())),
        "delreturn" if arg.is_empty() => CommandLine::DeleteReturn,
        "delreturn" => return Err("delreturn takes no argument".to_owned()),
        "returnname" if arg.is_empty() => return Err("usage: returnname TEXT".to_owned()),
        "returnname" => CommandLine::ReturnName(arg.to_owned()),
        _ => CommandLine::PanLaw(
            parse_pan_law(arg).ok_or_else(|| "usage: panlaw 0|-3|-4.5|-6".to_owned())?,
        ),
    };
    Ok(Some(command))
}

/// A bar count from 1 to [`MAX_PATTERN_BARS`]; `usage` names the command in the error.
fn parse_bars(arg: &str, usage: &str) -> Result<u32, String> {
    match arg.parse::<u32>() {
        Ok(bars) if (1..=MAX_PATTERN_BARS).contains(&bars) => Ok(bars),
        _ => Err(format!("usage: {usage} (1 to {MAX_PATTERN_BARS})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: Option<&str>, force: bool) -> CommandLine {
        CommandLine::Write {
            path: path.map(str::to_owned),
            force,
        }
    }

    fn edit(path: Option<&str>, force: bool) -> CommandLine {
        CommandLine::Edit {
            path: path.map(str::to_owned),
            force,
        }
    }

    #[test]
    fn parses_the_commands() {
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("  "), Ok(None));
        assert_eq!(parse("q"), Ok(Some(CommandLine::Quit { force: false })));
        assert_eq!(parse("q!"), Ok(Some(CommandLine::Quit { force: true })));
        assert_eq!(parse("w"), Ok(Some(write(None, false))));
        assert_eq!(
            parse("w my song.ron"),
            Ok(Some(write(Some("my song.ron"), false)))
        );
        assert_eq!(parse("w! a.ron"), Ok(Some(write(Some("a.ron"), true))));
        assert_eq!(parse("w!"), Ok(Some(write(None, true))));
        assert_eq!(parse("quit"), Ok(Some(CommandLine::Quit { force: false })));
        assert_eq!(parse("quit!"), Ok(Some(CommandLine::Quit { force: true })));
        assert_eq!(parse("write x"), Ok(Some(write(Some("x"), false))));
        assert_eq!(parse("write"), Ok(Some(write(None, false))));
        assert_eq!(parse("bpm 140.5"), Ok(Some(CommandLine::Bpm(140.5))));
        assert_eq!(parse("bars 8"), Ok(Some(CommandLine::Bars(8))));
        assert_eq!(parse("bars 1"), Ok(Some(CommandLine::Bars(1))));
        assert_eq!(parse("bars 64"), Ok(Some(CommandLine::Bars(64))));
        assert_eq!(parse("gate"), Ok(Some(CommandLine::Gate(None))));
        assert_eq!(parse("gate 500"), Ok(Some(CommandLine::Gate(Some(500)))));
        assert_eq!(parse("audio-restart"), parse("ar"));
        assert_eq!(parse("ar"), Ok(Some(CommandLine::AudioRestart)));
    }

    #[test]
    fn command_line_parses_e_new_wq() {
        assert_eq!(parse("e"), Ok(Some(edit(None, false))));
        assert_eq!(parse("e a b.ron"), Ok(Some(edit(Some("a b.ron"), false))));
        assert_eq!(parse("e! x"), Ok(Some(edit(Some("x"), true))));
        assert_eq!(parse("e!"), Ok(Some(edit(None, true))));
        assert_eq!(parse("new"), Ok(Some(CommandLine::New { force: false })));
        assert_eq!(parse("new!"), Ok(Some(CommandLine::New { force: true })));
        assert_eq!(parse("wq"), Ok(Some(CommandLine::WriteQuit)));
        assert_eq!(parse("x"), parse("wq"));
        assert_eq!(parse("w! a.ron"), Ok(Some(write(Some("a.ron"), true))));
        assert!(parse("wq now").is_err());
        assert!(parse("x now").is_err());
        assert!(parse("new file").is_err());
        assert!(parse("new! file").is_err());
    }

    #[test]
    fn parses_the_mixer_commands() {
        assert_eq!(parse("return"), Ok(Some(CommandLine::Return(None))));
        assert_eq!(
            parse("return Plate Verb"),
            Ok(Some(CommandLine::Return(Some("Plate Verb".to_owned()))))
        );
        assert_eq!(parse("delreturn"), Ok(Some(CommandLine::DeleteReturn)));
        assert!(parse("delreturn 1").is_err());
        assert_eq!(
            parse("returnname Hall"),
            Ok(Some(CommandLine::ReturnName("Hall".to_owned())))
        );
        assert!(parse("returnname").is_err());
        for (text, law) in [
            ("0", PanLaw::Zero),
            ("-3", PanLaw::Minus3dB),
            ("-4.5", PanLaw::Minus4_5dB),
            ("-6", PanLaw::Minus6dB),
        ] {
            assert_eq!(
                parse(&format!("panlaw {text}")),
                Ok(Some(CommandLine::PanLaw(law)))
            );
        }
        assert!(parse("panlaw").is_err());
        assert!(parse("panlaw -2").is_err());
        assert!(parse("panlaw loud").is_err());
    }

    #[test]
    fn mouse_parses_on_off_bare_and_rejects_junk() {
        for (text, on) in [
            ("mouse", None),
            ("mouse on", Some(true)),
            ("mouse  off ", Some(false)),
        ] {
            assert_eq!(parse(text), Ok(Some(CommandLine::Mouse(on))), "{text}");
        }
        for junk in ["mouse maybe", "mouse on off", "mouse ON"] {
            assert!(parse(junk).is_err(), "{junk}");
        }
    }

    #[test]
    fn the_recording_commands_take_their_values_or_nothing() {
        use RecordCommand::{CountIn, Latency, Metronome, Quantize};
        for (text, command) in [
            ("countin", CountIn(None)),
            ("countin 0", CountIn(Some(0))),
            ("countin 4", CountIn(Some(4))),
            ("metronome", Metronome(None)),
            ("metronome rec", Metronome(Some(MetronomeMode::Rec))),
            ("metronome off", Metronome(Some(MetronomeMode::Off))),
            ("metronome on", Metronome(Some(MetronomeMode::On))),
            ("recq", Quantize(None)),
            ("recq on", Quantize(Some(true))),
            ("latency", Latency(None)),
            ("latency auto", Latency(Some(LatencySetting::Auto))),
            ("latency 25", Latency(Some(LatencySetting::Ms(25)))),
        ] {
            assert_eq!(
                parse(text),
                Ok(Some(CommandLine::Record(command))),
                "{text}"
            );
        }
        for bad in [
            "countin 5",
            "countin -1",
            "metronome loud",
            "recq maybe",
            "latency -5",
            "latency 1001",
            "latency soon",
        ] {
            assert!(parse(bad).unwrap_err().starts_with("usage: "), "{bad}");
        }
    }

    #[test]
    fn midi_takes_on_off_or_nothing() {
        for (text, on) in [
            ("midi", None),
            ("midi on", Some(true)),
            ("midi off", Some(false)),
        ] {
            assert_eq!(parse(text), Ok(Some(CommandLine::Midi(on))), "{text}");
        }
        assert_eq!(parse("midi x"), Err("usage: midi [on|off]".to_owned()));
    }

    #[test]
    fn octave_parses_its_range() {
        assert_eq!(parse("octave"), Ok(Some(CommandLine::Octave(None))));
        assert_eq!(parse("octave 0"), Ok(Some(CommandLine::Octave(Some(0)))));
        assert_eq!(parse("octave 8"), Ok(Some(CommandLine::Octave(Some(8)))));
        for bad in ["octave 9", "octave -1", "octave x", "octave 4 5"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn long_names_do_what_the_short_ones_do() {
        for (short, long) in [
            ("q", "quit"),
            ("q!", "quit!"),
            ("w a", "write a"),
            ("w! a", "write! a"),
            ("e a", "edit a"),
            ("e! a", "edit! a"),
            ("wq", "x"),
            ("ar", "audio-restart"),
        ] {
            assert!(matches!(parse(short), Ok(Some(_))), "{short}");
            assert_eq!(parse(long), parse(short), "{long}");
        }
    }

    #[test]
    fn every_listed_name_and_alias_is_parsed() {
        let mut listed: Vec<&str> = Vec::new();
        for (usage, description) in COMMANDS {
            assert!(!description.is_empty(), "{usage}");
            assert!(usage.starts_with(':'), "{usage}");
            for name in names(usage) {
                let unknown = Err(format!("Unknown command: {name}"));
                assert_ne!(parse(name), unknown, "{name} is listed");
                listed.push(name);
            }
        }
        let count = listed.len();
        listed.sort_unstable();
        listed.dedup();
        assert_eq!(listed.len(), count, "a name is listed once");
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "bpm",
            "bpm fast",
            "bpm NaN",
            "q now",
            "wq now",
            "new file",
            "bars",
            "bars 0",
            "bars 65",
            "bars -2",
            "ar now",
            "gate fast",
            "gate -5",
            "bars 2.5",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("frob"), Err("Unknown command: frob".to_owned()));
    }
}
