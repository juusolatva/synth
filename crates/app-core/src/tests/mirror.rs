//! Engine-mirror property test (PLAN.md 10): after any sequence of edits the
//! last score and patch the engine was sent equal a from-scratch compile of
//! the project, with the outbox in between (also while the engine queue is
//! blocked and commands pile up).

use engine::synth::compile_patch;
use project::compile::{Score, compile_all};
use project::edit::Edit;
use project::ids::PatternId;
use project::model::Clip;
use proptest::prelude::*;

use super::{last_instrument_patch, last_score, press, type_command};
use crate::{App, default_song};

#[derive(Debug, Clone)]
enum Op {
    Key(&'static str),
    Bpm(u16),
    /// `:bars N`: resizes the edited pattern (and its clip and loop).
    Bars(u8),
    /// Time passes (ms): lets velocity edits coalesce or not.
    Wait(u16),
    /// The engine queue stops accepting commands, or accepts them again.
    Block,
    Unblock,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => Just(Op::Key("enter")),
        2 => Just(Op::Key("x")),
        3 => Just(Op::Key("]")),
        3 => Just(Op::Key("[")),
        3 => Just(Op::Key("l")),
        2 => Just(Op::Key("h")),
        2 => Just(Op::Key("L")),
        2 => Just(Op::Key("k")),
        2 => Just(Op::Key("j")),
        1 => Just(Op::Key("K")),
        1 => Just(Op::Key("J")),
        1 => Just(Op::Key("}")),
        1 => Just(Op::Key("{")),
        2 => Just(Op::Key("ctrl-l")),
        3 => Just(Op::Key("u")),
        3 => Just(Op::Key("ctrl-r")),
        2 => Just(Op::Key("space")),
        2 => (20u16..400).prop_map(Op::Bpm),
        2 => (1u8..9).prop_map(Op::Bars),
        2 => (0u16..800).prop_map(Op::Wait),
        1 => Just(Op::Block),
        1 => Just(Op::Unblock),
        // The picker: open, move, confirm.
        2 => Just(Op::Key("p")),
        2 => Just(Op::Key("down")),
        2 => Just(Op::Key("up")),
    ]
}

/// The default song plus a second pattern with its own clip.
fn start_app() -> App {
    let mut app = App::recording(default_song());
    let track = app.project.tracks[0].id;
    let mut second = app.project.patterns[0].clone();
    second.id = PatternId(app.project.alloc_id());
    second.name = "Pattern 2".into();
    let id = second.id;
    assert!(app.edit("Add pattern", Edit::AddPattern { pattern: second }, None));
    let clip = Clip {
        id: project::ids::ClipId(app.project.alloc_session_id()),
        pattern: id,
        start: 15360, // after the default 4-bar clip
        length: 7680,
        ..Clip::default()
    };
    assert!(app.edit("Add clip", Edit::AddClip { track, clip }, None));
    app
}

fn same_content(a: &Score, b: &Score) -> bool {
    a.tracks == b.tracks
        && a.tempo == b.tempo
        && a.loop_region == b.loop_region
        && a.song_end == b.song_end
}

fn check(app: &App) {
    let expected = compile_all(&app.project, 48_000);
    let got = last_score(app).expect("a score was sent");
    assert!(
        same_content(got, &expected),
        "last SetScore differs from a full compile:\n got {got:?}\n want {expected:?}"
    );
    for track in &app.project.tracks {
        let project::model::InstrumentRef::Synth(id) = track.instrument;
        let spec = app.project.patches.iter().find(|p| p.id == id).unwrap();
        assert_eq!(
            last_instrument_patch(app, track.slot.0),
            Some(compile_patch(spec)),
            "track slot {}",
            track.slot.0
        );
    }
}

fn unblock(app: &mut App) {
    app.recorder.as_mut().unwrap().room = usize::MAX;
    app.flush();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_engine_mirrors_the_project(ops in prop::collection::vec(op(), 1..60)) {
        let mut app = start_app();
        let mut now = 1000u64;
        let mut blocked = false;
        for op in ops {
            match op {
                Op::Key(k) => press(&mut app, k),
                Op::Bpm(n) => {
                    // A picker left open would swallow the command line's `:`.
                    press(&mut app, "esc");
                    type_command(&mut app, &format!("bpm {n}"));
                }
                Op::Bars(n) => {
                    press(&mut app, "esc");
                    type_command(&mut app, &format!("bars {n}"));
                }
                Op::Wait(ms) => {
                    now += u64::from(ms);
                    app.tick(now);
                }
                Op::Block => {
                    app.recorder.as_mut().unwrap().room = 0;
                    blocked = true;
                }
                Op::Unblock => {
                    unblock(&mut app);
                    blocked = false;
                }
            }
            if !blocked {
                check(&app);
            }
        }
        unblock(&mut app);
        check(&app);
        prop_assert!(app.outbox.is_empty());
    }
}
