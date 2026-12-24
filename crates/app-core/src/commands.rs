//! The `:` commands as the help lists them.

/// Every command: how it is typed, each name and alias with its colon, and
/// what it does. [`parse`](crate::command_line::parse) knows no other name.
pub(crate) const COMMANDS: &[(&str, &str)] = &[
    (":q :quit", "Quit (not with unsaved changes)"),
    (":q! :quit!", "Quit, losing unsaved changes"),
    (":w :write [PATH]", "Save the song"),
    (":w! :write! [PATH]", "Save over another file"),
    (":wq :x", "Save, then quit"),
    (":e :edit [PATH]", "Open a song, or reload this one"),
    (":e! :edit! [PATH]", "The same, losing unsaved changes"),
    (":new", "Start a new song"),
    (":new!", "New song, losing unsaved changes"),
    (":bpm N", "Set the tempo"),
    (":bars N", "Length of the pattern in bars"),
    (":newpat [BARS]", "New pattern and a clip of it"),
    (":clone", "Copy the pattern"),
    (":name TEXT", "Rename the pattern"),
    (":track", "New track"),
    (":deltrack", "Delete the track"),
    (":trackname TEXT", "Rename the track"),
    (":return [NAME]", "New return with a reverb"),
    (
        ":delreturn",
        "Delete the Mixer cursor's return, else the last",
    ),
    (":returnname TEXT", "Rename that return"),
    (":panlaw 0|-3|-4.5|-6", "Set the pan law"),
    (
        ":export [OPTIONS] [PATH]",
        "Export a WAV: loop, 16|24|32, 44100|48000",
    ),
    (":export! ...", "Export over an existing file"),
    (":export-cancel", "Stop the export"),
    (":gate [MS]", "Audition length; bare shows it"),
    (":octave [0-8]", "Octave of the piano and Insert keys"),
    (":countin [0-4]", "Bars of count-in before a take"),
    (":metronome [off|rec|on]", "When the metronome clicks"),
    (":recq [on|off]", "Snap note starts while recording"),
    (":latency [0-1000|auto]", "How late played keys are"),
    (":mouse [on|off]", "Capture the mouse, or select text"),
    (":midi [on|off]", "Use connected MIDI keyboards"),
    (":audio-restart :ar", "Reopen the audio stream"),
];

/// The names and aliases in a command's usage text.
pub(crate) fn names(usage: &str) -> impl Iterator<Item = &str> {
    usage
        .split_whitespace()
        .filter_map(|word| word.strip_prefix(':'))
}
