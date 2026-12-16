//! App-level tests: behaviour (`behavior`) and the engine-mirror property
//! test (`mirror`).

mod behavior;
mod gaps;
mod mirror;

use engine::Command;
use project::compile::Score;

use crate::{App, KeyChord};

/// Presses a key given as a chord string.
pub(super) fn press(app: &mut App, chord: &str) {
    let chord: KeyChord = chord.parse().unwrap_or_else(|e| panic!("{chord}: {e}"));
    app.dispatch_key(chord);
}

/// Types a command line: `:` then the text then Enter.
pub(super) fn type_command(app: &mut App, text: &str) {
    press(app, ":");
    for c in text.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(app, "enter");
}

/// The default song shrunk to a one-bar pattern, clip and loop, for tests that
/// count loop wraps in a short render.
pub(super) fn one_bar_song() -> project::Project {
    let mut p = crate::default_song();
    let bar = project::timing::bar_ticks(4, 4);
    p.patterns[0].length = bar;
    p.tracks[0].clips[0].length = bar;
    p.loop_region = Some(project::model::LoopRegion { start: 0, end: bar });
    p
}

pub(super) fn sent(app: &App) -> &[Command] {
    &app.recorder.as_ref().expect("a recording app").sent
}

/// The newest `SetScore` the engine was sent.
pub(super) fn last_score(app: &App) -> Option<&Score> {
    sent(app).iter().rev().find_map(|c| match c {
        Command::SetScore(s) => Some(&**s),
        _ => None,
    })
}

/// The newest `SetPatch` the engine was sent.
pub(super) fn last_patch(app: &App) -> Option<&engine::PatchSwap> {
    sent(app).iter().rev().find_map(|c| match c {
        Command::SetPatch(p) => Some(&**p),
        _ => None,
    })
}
