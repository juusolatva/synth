//! The Instrument list's scroll after the edited track (and so the patch) changed.

use project::ids::PatchId;

use super::{press, type_command};
use crate::{App, default_song};

#[test]
fn changing_the_track_to_a_shorter_patch_keeps_the_clamped_row_in_view() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    let mut short = app.project.patches[0].clone();
    short.id = PatchId(900);
    short.oscs.truncate(1);
    app.project.tracks[1].instrument = project::model::InstrumentRef::Synth(short.id);
    app.project.patches.push(short);
    app.set_viewport(crate::Viewport {
        inst_rows: 5,
        ..app.ui.viewport
    });
    press(&mut app, "1");
    press(&mut app, "k");
    press(&mut app, "3");
    for _ in 0..200 {
        press(&mut app, "j");
    }
    let long = app.view().instrument.unwrap();
    assert!(long.first > 0, "the long list is scrolled");
    // Back to the arrangement and down to the track with the shorter patch.
    press(&mut app, "1");
    press(&mut app, "j");
    press(&mut app, "3");
    let v = app.view().instrument.unwrap();
    assert!(v.rows.len() < long.rows.len());
    assert!(
        (v.first..v.first + 5).contains(&v.selected),
        "first {} selected {} of {}",
        v.first,
        v.selected,
        v.rows.len()
    );
}
