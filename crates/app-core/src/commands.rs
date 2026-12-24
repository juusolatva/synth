//! The `:` commands as the help lists them.

/// A command as the help lists it.
pub(crate) struct CommandHelp {
    /// The name and its aliases, as the parser takes them.
    pub names: &'static [&'static str],
    pub usage: &'static str,
    pub description: &'static str,
}

/// Every command: [`parse`](crate::command_line::parse) knows no other name.
pub(crate) const COMMANDS: &[CommandHelp] = &[
    CommandHelp {
        names: &["q", "quit"],
        usage: ":q :quit",
        description: "Quit (not with unsaved changes)",
    },
    CommandHelp {
        names: &["q!", "quit!"],
        usage: ":q! :quit!",
        description: "Quit, losing unsaved changes",
    },
    CommandHelp {
        names: &["w", "write"],
        usage: ":w :write [PATH]",
        description: "Save the song",
    },
    CommandHelp {
        names: &["w!", "write!"],
        usage: ":w! :write! [PATH]",
        description: "Save over another file",
    },
    CommandHelp {
        names: &["wq", "x"],
        usage: ":wq :x",
        description: "Save, then quit",
    },
    CommandHelp {
        names: &["e", "edit"],
        usage: ":e :edit [PATH]",
        description: "Open a song, or reload this one",
    },
    CommandHelp {
        names: &["e!", "edit!"],
        usage: ":e! :edit! [PATH]",
        description: "The same, losing unsaved changes",
    },
    CommandHelp {
        names: &["new"],
        usage: ":new",
        description: "Start a new song",
    },
    CommandHelp {
        names: &["new!"],
        usage: ":new!",
        description: "New song, losing unsaved changes",
    },
    CommandHelp {
        names: &["bpm"],
        usage: ":bpm N",
        description: "Set the tempo",
    },
    CommandHelp {
        names: &["bars"],
        usage: ":bars N",
        description: "Length of the pattern in bars",
    },
    CommandHelp {
        names: &["newpat"],
        usage: ":newpat [BARS]",
        description: "New pattern and a clip of it",
    },
    CommandHelp {
        names: &["clone"],
        usage: ":clone",
        description: "Copy the pattern",
    },
    CommandHelp {
        names: &["name"],
        usage: ":name TEXT",
        description: "Rename the pattern",
    },
    CommandHelp {
        names: &["track"],
        usage: ":track",
        description: "New track",
    },
    CommandHelp {
        names: &["deltrack"],
        usage: ":deltrack",
        description: "Delete the track",
    },
    CommandHelp {
        names: &["trackname"],
        usage: ":trackname TEXT",
        description: "Rename the track",
    },
    CommandHelp {
        names: &["return"],
        usage: ":return [NAME]",
        description: "New return with a reverb",
    },
    CommandHelp {
        names: &["delreturn"],
        usage: ":delreturn",
        description: "Delete the Mixer cursor's return, else the last",
    },
    CommandHelp {
        names: &["returnname"],
        usage: ":returnname TEXT",
        description: "Rename that return",
    },
    CommandHelp {
        names: &["panlaw"],
        usage: ":panlaw 0|-3|-4.5|-6",
        description: "Set the pan law",
    },
    CommandHelp {
        names: &["export"],
        usage: ":export [OPTIONS] [PATH]",
        description: "Export a WAV: loop, 16|24|32, 44100|48000",
    },
    CommandHelp {
        names: &["export!"],
        usage: ":export! ...",
        description: "Export over an existing file",
    },
    CommandHelp {
        names: &["export-cancel"],
        usage: ":export-cancel",
        description: "Stop the export",
    },
    CommandHelp {
        names: &["gate"],
        usage: ":gate [MS]",
        description: "Audition length; bare shows it",
    },
    CommandHelp {
        names: &["octave"],
        usage: ":octave [0-8]",
        description: "Octave of the piano and Insert keys",
    },
    CommandHelp {
        names: &["countin"],
        usage: ":countin [0-4]",
        description: "Bars of count-in before a take",
    },
    CommandHelp {
        names: &["metronome"],
        usage: ":metronome [off|rec|on]",
        description: "When the metronome clicks",
    },
    CommandHelp {
        names: &["recq"],
        usage: ":recq [on|off]",
        description: "Snap note starts while recording",
    },
    CommandHelp {
        names: &["latency"],
        usage: ":latency [0-1000|auto]",
        description: "How late played keys are",
    },
    CommandHelp {
        names: &["mouse"],
        usage: ":mouse [on|off]",
        description: "Capture the mouse, or select text",
    },
    CommandHelp {
        names: &["midi"],
        usage: ":midi [on|off]",
        description: "Use connected MIDI keyboards",
    },
    CommandHelp {
        names: &["audio-restart", "ar"],
        usage: ":audio-restart :ar",
        description: "Reopen the audio stream",
    },
];
