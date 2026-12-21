//! The `:` command line: parsing only. `App` runs the parsed command.

/// A parsed command line.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandLine {
    /// `:q` (or `:q!` with `force`).
    Quit { force: bool },
    /// `:w`, or `:w PATH`.
    Write(Option<String>),
    /// `:bpm N`.
    Bpm(f32),
    /// `:bars N`: the edited pattern's length in bars.
    Bars(u32),
    /// `:gate [MS]`: the instrument audition's gate; `None` shows it.
    Gate(Option<u32>),
    /// `:audio-restart` (or `:ar`): reopen the audio stream.
    AudioRestart,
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
    match name {
        "" => Ok(None),
        "q" | "quit" => no_arg(CommandLine::Quit { force: false }),
        "q!" | "quit!" => no_arg(CommandLine::Quit { force: true }),
        "w" | "write" => Ok(Some(CommandLine::Write(
            (!arg.is_empty()).then(|| arg.to_owned()),
        ))),
        "audio-restart" | "ar" => no_arg(CommandLine::AudioRestart),
        "gate" if arg.is_empty() => Ok(Some(CommandLine::Gate(None))),
        "gate" => arg
            .parse::<u32>()
            .map(|ms| Some(CommandLine::Gate(Some(ms))))
            .map_err(|_| "usage: gate [MS]".to_owned()),
        "bpm" => match arg.parse::<f32>() {
            Ok(bpm) if bpm.is_finite() => Ok(Some(CommandLine::Bpm(bpm))),
            _ => Err("usage: bpm NUMBER".to_owned()),
        },
        "bars" => match arg.parse::<u32>() {
            Ok(bars) if (1..=MAX_PATTERN_BARS).contains(&bars) => Ok(Some(CommandLine::Bars(bars))),
            _ => Err(format!("usage: bars N (1 to {MAX_PATTERN_BARS})")),
        },
        other => Err(format!("Unknown command: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_commands() {
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("  "), Ok(None));
        assert_eq!(parse("q"), Ok(Some(CommandLine::Quit { force: false })));
        assert_eq!(parse("q!"), Ok(Some(CommandLine::Quit { force: true })));
        assert_eq!(parse("w"), Ok(Some(CommandLine::Write(None))));
        assert_eq!(
            parse("w my song.ron"),
            Ok(Some(CommandLine::Write(Some("my song.ron".to_owned()))))
        );
        assert_eq!(parse("quit"), Ok(Some(CommandLine::Quit { force: false })));
        assert_eq!(parse("quit!"), Ok(Some(CommandLine::Quit { force: true })));
        assert_eq!(
            parse("write x"),
            Ok(Some(CommandLine::Write(Some("x".to_owned()))))
        );
        assert_eq!(parse("write"), Ok(Some(CommandLine::Write(None))));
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
    fn rejects_bad_input() {
        assert!(parse("bpm").is_err());
        assert!(parse("bpm fast").is_err());
        assert!(parse("bpm NaN").is_err());
        assert!(parse("q now").is_err());
        assert!(parse("bars").is_err());
        assert!(parse("bars 0").is_err());
        assert!(parse("bars 65").is_err());
        assert!(parse("bars -2").is_err());
        assert!(parse("ar now").is_err());
        assert!(parse("gate fast").is_err());
        assert!(parse("gate -5").is_err());
        assert!(parse("bars 2.5").is_err());
        assert_eq!(parse("frob"), Err("Unknown command: frob".to_owned()));
    }
}
