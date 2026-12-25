//! Random sessions on the Instrument screen's two pages with keys and mouse
//! (M13b): whatever is pressed, clicked or dragged, the engine has what a
//! fresh build of the project has, the song survives a save, and undo and redo
//! lead to the same songs.

use project::file::{project_from_ron, project_to_ron};
use proptest::prelude::*;

use super::hit::{SIZES, body_of};
use super::mirror::check;
use super::pointer_arr::{down, drag, up};
use super::pointer_instrument::set_inst_body;
use super::{press, type_command};
use crate::piano::PlayMode;
use crate::{App, Mode, default_song};

/// Cells of the Instrument screen's body at 100x30.
type Cell = (u16, u16);

#[derive(Debug, Clone)]
enum Step {
    Key(&'static str),
    Moves(&'static str),
    Command(&'static str),
    Click(Cell),
    Drag(Cell, Vec<Cell>, bool),
}

/// What a player does on the page, as whole key sequences.
const MOVES: [&str; 9] = [
    "3 f",
    "i enter",
    "i j j enter",
    "i j j j j enter",
    "R S enter",
    "S j enter",
    "j j j enter",
    "e j l l e",
    "K f f J",
];

const KEYS: [&str; 34] = [
    "f",
    "j",
    "k",
    "h",
    "l",
    "H",
    "L",
    "0",
    "enter",
    "esc",
    "e",
    "i",
    "S",
    "x",
    "b",
    "<",
    ">",
    "m",
    "p",
    "R",
    "a",
    "K",
    "J",
    "u",
    "ctrl-r",
    "s",
    "1",
    "2",
    "3",
    "4",
    "?",
    "down",
    "7",
    "backspace",
];

/// Mostly the list's marks and bars, sometimes anywhere.
fn cell() -> impl Strategy<Value = Cell> {
    prop_oneof![
        3 => (0u16..48, 0u16..24),
        2 => (28u16..48, 0u16..18),
        1 => (0u16..100, 0u16..26),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        8 => prop::sample::select(&KEYS[..]).prop_map(Step::Key),
        6 => prop::sample::select(&MOVES[..]).prop_map(Step::Moves),
        1 => prop::sample::select(&["return", "delreturn", "track", "deltrack"][..])
            .prop_map(Step::Command),
        6 => cell().prop_map(Step::Click),
        3 => (cell(), prop::collection::vec(cell(), 1..4), any::<bool>())
            .prop_map(|(from, to, esc)| Step::Drag(from, to, esc)),
    ]
}

fn run(app: &mut App, step: &Step) {
    let body = app.ui.viewport.body;
    let at = |(col, row): Cell| (body.x + col, body.y + row);
    match step {
        Step::Key(key) => press(app, key),
        Step::Moves(keys) => keys.split(' ').for_each(|key| press(app, key)),
        Step::Command(text) => {
            press(app, "esc");
            press(app, "esc");
            type_command(app, text);
        }
        Step::Click(cell) => {
            down(app, at(*cell));
            up(app, at(*cell));
        }
        Step::Drag(from, to, esc) => {
            down(app, at(*from));
            for cell in to {
                drag(app, at(*cell));
            }
            if *esc {
                press(app, "esc");
            }
            up(app, at(to[to.len() - 1]));
        }
    }
}

/// `esc` for each layer a session can leave open: the help, a selection, then
/// insert mode, where `u` would be a note.
fn leave_everything(app: &mut App) {
    for _ in 0..3 {
        press(app, "esc");
    }
}

/// Help over a selection in insert mode takes the most `esc` to leave. With
/// one fewer, a session's undo loop once never ended.
#[test]
fn a_session_can_leave_help_over_a_selection_in_insert_mode() {
    let mut app = App::mirrored(default_song());
    set_inst_body(&mut app, body_of(SIZES[0].0, SIZES[0].1));
    for step in [
        Step::Key("2"),
        Step::Moves("i enter"),
        Step::Drag((6, 2), vec![(0, 0)], false),
        Step::Key("?"),
    ] {
        run(&mut app, &step);
    }
    assert!(app.ui.help.is_some());
    assert_eq!(app.ui.mode, Mode::Visual);
    leave_everything(&mut app);
    assert!(app.ui.help.is_none());
    assert_eq!(app.ui.mode, Mode::Normal);
    assert_eq!(app.ui.play_mode, PlayMode::Off);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn any_session_keeps_the_engine_and_the_song_in_step(
        synth in any::<bool>(),
        steps in prop::collection::vec(step(), 1..60),
    ) {
        let mut app = App::mirrored(default_song());
        set_inst_body(&mut app, body_of(SIZES[0].0, SIZES[0].1));
        press(&mut app, "3");
        if !synth {
            super::kit_ops::choose(&mut app, "Drum Kit");
        }
        press(&mut app, "f");
        app.history.clear();
        let start = app.project.clone();
        let mut now = 0;
        for step in &steps {
            now += 700;
            app.set_now_ms(now);
            run(&mut app, step);
        }
        leave_everything(&mut app);
        check(&mut app);
        let end = app.project.clone();
        let saved = project_from_ron(&project_to_ron(&end)).unwrap();
        prop_assert_eq!(&saved, &end);
        while app.history.undo_len() > 0 {
            let steps = app.history.undo_len();
            press(&mut app, "u");
            prop_assert!(app.history.undo_len() < steps, "`u` took nothing back");
        }
        check(&mut app);
        prop_assert_eq!(&app.project, &start);
        for _ in 0..steps.len() * 2 {
            press(&mut app, "ctrl-r");
        }
        check(&mut app);
    }
}
