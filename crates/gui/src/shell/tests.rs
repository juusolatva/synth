//! The shell without a window: events in, the app's state out.

use app_core::{
    ArrGeom, InstGeom, KeyChord, KeyInput, KeyPhase, LANE_ROWS, Modifiers, RollGeom, Within,
};
use eframe::egui::{Key, PointerButton, Pos2};
use frontend::args::RunArgs;

use super::*;
use crate::draw::tests::{demo, grid_of};

fn devices() -> Devices {
    Devices::new(&RunArgs {
        no_audio: true,
        no_midi: true,
        ..RunArgs::default()
    })
}

fn no_signal() -> StopFlag {
    StopFlag::default()
}

/// Runs `check` on a shell over the demo song.
fn with_shell(check: impl FnOnce(&mut Shell, Grid)) {
    let (mut app, grid) = demo(100, 30);
    let mut io = devices();
    check(&mut Shell::new(&mut app, &mut io, no_signal()), grid);
}

fn key(key: Key, pressed: bool, modifiers: egui::Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

/// The events of typing `c`.
fn typed(c: char) -> Vec<Event> {
    let name = c.to_ascii_uppercase().to_string();
    let native = Key::from_name(&name).unwrap_or(Key::Slash);
    let none = egui::Modifiers::NONE;
    vec![
        key(native, true, none),
        Event::Text(c.to_string()),
        key(native, false, none),
    ]
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// One frame with `events`.
fn frame(shell: &mut Shell, grid: Grid, events: Vec<Event>) {
    let now_ms = shell.last_input_ms + 20;
    shell.events.extend(events);
    shell.step(grid, now_ms);
}

#[test]
fn a_tab_click_changes_the_screen_but_not_under_an_overlay() {
    with_shell(|shell, grid| {
        let mixer = grid.at(29.5, 3.5);
        frame(shell, grid, vec![button(mixer, true), button(mixer, false)]);
        assert_eq!(shell.app.view().screen, Screen::Mixer);
        frame(shell, grid, typed('?'));
        assert!(shell.app.view().help.is_some());
        let first = grid.at(2.5, 3.5);
        frame(shell, grid, vec![button(first, true), button(first, false)]);
        assert_eq!(shell.app.view().screen, Screen::Mixer);
    });
}

/// eframe keeps the input of a hidden window's frame and gives it again, with
/// what is new, to the next one.
#[test]
fn a_key_pressed_as_the_window_hides_counts_once() {
    with_shell(|shell, grid| {
        let ctx = Context::default();
        let muted = |shell: &Shell| shell.app.view().arrangement.unwrap().tracks[0].muted;
        let mut kept = egui::RawInput {
            events: typed('M'),
            ..Default::default()
        };
        for now_ms in (100..).step_by(100).take(4) {
            eframe::App::raw_input_hook(shell, &ctx, &mut kept);
            shell.step(grid, now_ms);
            assert!(muted(shell), "at {now_ms}");
        }
    });
}

#[test]
fn a_press_on_a_bar_sets_its_parameter() {
    with_shell(|shell, grid| {
        shell.app.dispatch(Action::ScreenInstrument);
        // The first parameter, below the heading of its section: 1 to 16
        // voices, so that three fifths of the bar are 10 of them.
        let bar = InstGeom::new(grid.areas().body).bar(1);
        let place = f32::from(bar.x) + f32::from(bar.w) * 0.6;
        let at = grid.at(place, f32::from(bar.y) + 0.5);
        frame(shell, grid, vec![button(at, true), button(at, false)]);
        assert!(shell.app.is_dirty());
        let rows = shell.app.view().instrument.unwrap().rows;
        assert_eq!(rows[1].value_text, "10", "{:?}", rows[1]);
    });
}

#[test]
fn the_mouse_pointer_shows_what_it_can_resize() {
    with_shell(|shell, grid| {
        let view = shell.app.view();
        let clip = &view.arrangement.as_ref().unwrap().tracks[0].clips[0];
        let lanes = ArrGeom::new(grid.areas().body).lanes();
        let end = f32::from(lanes.x) + clip.end_eighths as f32 / 8.0;
        let mut look = |col: f32| {
            let at = grid.at(col, f32::from(lanes.y) + 0.5);
            frame(shell, grid, vec![Event::PointerMoved(at)]);
            shell.cursor(&shell.app.view(), &grid)
        };
        assert_eq!(look(end - 0.2), CursorIcon::ResizeHorizontal);
        assert_eq!(look(end - 2.0), CursorIcon::Default);
    });
}

#[test]
fn a_signal_ends_the_session() {
    with_shell(|shell, grid| {
        let stop = signal_that_came();
        shell.stop = stop;
        frame(shell, grid, Vec::new());
        assert!(shell.app.should_quit());
    });
}

/// A flag that a signal has set.
fn signal_that_came() -> StopFlag {
    let flag = frontend::signals::register_signals(&[USR1]).unwrap();
    let pid = std::process::id().to_string();
    let sent = std::process::Command::new("kill")
        .args(["-USR1", &pid])
        .status();
    assert!(sent.unwrap().success());
    let start = Instant::now();
    while !flag.is_set() && start.elapsed() < Duration::from_secs(5) {
        std::thread::yield_now();
    }
    flag
}

/// SIGUSR1 on Linux.
const USR1: i32 = 10;

#[test]
fn nothing_after_a_quit_is_handled() {
    with_shell(|shell, grid| {
        let ctrl_c = key(Key::C, true, egui::Modifiers::CTRL);
        let events = [vec![ctrl_c], typed('4')].concat();
        frame(shell, grid, events);
        assert!(shell.app.should_quit());
        assert_eq!(shell.app.view().screen, Screen::Arrangement);
    });
}

#[test]
fn frames_are_fast_after_input_and_slow_when_nothing_moves() {
    with_shell(|shell, _| {
        let view = shell.app.view();
        assert_eq!(shell.frame_interval(&view), BUSY);
        shell.start = Instant::now()
            .checked_sub(Duration::from_millis(BUSY_AFTER_INPUT_MS + 1_000))
            .unwrap();
        assert_eq!(shell.frame_interval(&view), IDLE);
        let mut playing = view;
        playing.transport.playing = true;
        assert_eq!(shell.frame_interval(&playing), BUSY);
    });
}

/// One step of a session, as both frontends get it.
enum Step {
    Type(&'static str),
    /// A press, a move and a release, between cells.
    Drag((u16, u16), (u16, u16)),
    DoubleClick((u16, u16)),
    Enter,
    Save(std::path::PathBuf),
}

/// The step as the events of a window.
fn as_events(step: &Step, grid: &Grid) -> Vec<Event> {
    let mid = |(col, row): (u16, u16)| grid.at(f32::from(col) + 0.3, f32::from(row) + 0.7);
    let enter = || key(Key::Enter, true, egui::Modifiers::NONE);
    match step {
        Step::Type(text) => text.chars().flat_map(typed).collect(),
        Step::Drag(from, to) => vec![
            Event::PointerMoved(mid(*from)),
            button(mid(*from), true),
            Event::PointerMoved(mid(*to)),
            button(mid(*to), false),
        ],
        Step::DoubleClick(at) => [true, false, true, false]
            .map(|pressed| button(mid(*at), pressed))
            .to_vec(),
        Step::Enter => vec![enter()],
        Step::Save(path) => {
            let line = format!(":w {}", path.display());
            let mut events: Vec<Event> = line.chars().flat_map(typed).collect();
            events.push(enter());
            events
        }
    }
}

/// The step as a bare app gets it: chords, cells and the place in them. A
/// terminal has no such place, and its drags are as coarse as its cells.
fn as_terminal(step: &Step, app: &mut App) {
    let mut press = |chord| {
        app.dispatch_input(KeyInput {
            chord,
            phase: KeyPhase::Press,
        });
    };
    match step {
        Step::Type(text) => text.chars().map(KeyChord::char).for_each(press),
        Step::Enter => press(KeyChord::plain(app_core::Key::Enter)),
        Step::Save(path) => {
            let line = format!(":w {}", path.display());
            line.chars().map(KeyChord::char).for_each(&mut press);
            press(KeyChord::plain(app_core::Key::Enter));
        }
        Step::Drag(from, to) => point(app, &[(DOWN, *from), (DRAG, *to), (UP, *to)]),
        Step::DoubleClick(at) => {
            point(app, &[(DOWN, *at), (UP, *at), (DOWN, *at), (UP, *at)]);
        }
    }
}

const DOWN: PointerKind = PointerKind::Down(Button::Left);
const DRAG: PointerKind = PointerKind::Drag(Button::Left);
const UP: PointerKind = PointerKind::Up(Button::Left);

/// The place in a cell of `as_events`, as the grid tells it.
const PLACE: Within = Within { x: 76, y: 179 };

fn point(app: &mut App, events: &[(PointerKind, (u16, u16))]) {
    for &(kind, (col, row)) in events {
        app.dispatch_pointer(Pointer {
            kind,
            col,
            row,
            mods: Modifiers::default(),
            within: Some(PLACE),
        });
    }
}

/// Where a fader's cap is and a place `rows` above it, on the Mixer.
fn fader_drag(grid: &Grid, rows: u16) -> Step {
    let (mut app, _) = demo(120, 36);
    app.dispatch(Action::ScreenMixer);
    app.set_viewport(grid.viewport());
    let view = app.view();
    let mixer = view.mixer.as_ref().unwrap();
    let layout = &mixer.layout;
    let (x, y) = layout.absolute_origin(grid.areas().body);
    let cap = app_core::fader_cap_row(mixer.strips[0].fader_fill, layout.fader_rows());
    let at = (
        x + u16::from(layout.fader_col),
        y + layout.rows.meter_top + 1 + u16::from(cap),
    );
    Step::Drag(at, (at.0, at.1 + rows))
}

/// The session did change what it is about.
fn assert_session_shows(terminal: &mut App, original: &ViewSnapshot) {
    let strips = terminal.view().mixer.expect("the Mixer").strips;
    assert!(strips.iter().any(|s| s.fader_db < -1.0), "no fader moved");
    assert!(strips.iter().any(|s| s.pan > 0.0), "nothing panned");
    let notes = terminal.view().roll.notes;
    let moved = notes.iter().max_by_key(|n| n.id).expect("the new note");
    assert_eq!((moved.col, u16::from(moved.row)), (16, 4));
    terminal.dispatch(Action::ScreenInstrument);
    as_terminal(&Step::Enter, terminal);
    let sound = |app: &App| app.view().instrument.expect("the sound");
    let editor = sound(terminal).editor.expect("the effect editor");
    assert!(!editor.rows[1].is_default, "{:?}", editor.rows[1]);
    terminal.dispatch(Action::InstrumentPage);
    let voices = sound(terminal).rows[1].fill;
    assert!(voices > 0.7, "{voices}");
    terminal.dispatch(Action::InstrumentModPage);
    let slot = &sound(terminal).matrix.expect("the mod slots").slots[0];
    assert!(!slot.changed[..3].contains(&false), "{slot:?}");
    terminal.dispatch(Action::ScreenArrangement);
    assert_ne!(terminal.view().arrangement, original.arrangement);
}

/// The milestone's criterion: one session on one song gives the same file from
/// both frontends.
#[test]
fn both_frontends_edit_a_song_alike() {
    let dir = std::env::temp_dir().join(format!("synth-gui-parity-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let grid = grid_of(120, 36);
    let lanes = ArrGeom::new(grid.areas().body).lanes();
    let roll = RollGeom::new(grid.areas().body, LANE_ROWS).grid();
    let note = (roll.x + 8, roll.y + 6);
    let inst = InstGeom::new(grid.areas().body);
    let voices = inst.bar(1);
    let amount = inst.matrix().bar(0);
    let steps = |name: &str| {
        [
            // A new track with a clip, which is dragged and resized; the track
            // muted and soloed, and the solo undone.
            Step::Type("Tn"),
            Step::Drag((lanes.x + 2, lanes.y + 2), (lanes.x + 34, lanes.y + 2)),
            Step::Type("+Ms"),
            Step::Type("u"),
            // In its pattern a note, moved in time and pitch.
            Step::Type("2"),
            Step::DoubleClick(note),
            Step::Drag(note, (note.0 + 8, note.1 - 2)),
            // Its sound: a parameter's bar dragged, a mod slot set by keys and
            // its amount by a drag, and an effect added and changed.
            Step::Type("3"),
            Step::Drag((voices.x + 1, voices.y), (voices.x + 6, voices.y)),
            Step::Type("mll]ll"),
            Step::Drag((amount.x + 4, amount.y), (amount.x + 7, amount.y)),
            Step::Type("fi"),
            Step::Enter,
            Step::Enter,
            Step::Type("jhh"),
            // On the Mixer a fader dragged down, and the other track panned.
            Step::Type("4"),
            fader_drag(&grid, 4),
            Step::Type("lL"),
            Step::Save(dir.join(name)),
        ]
    };

    let (mut terminal, _) = demo(120, 36);
    terminal.set_viewport(grid.viewport());
    let original = terminal.view();
    for (step, now_ms) in steps("terminal.song.ron")
        .iter()
        .zip((1000..).step_by(1000))
    {
        terminal.set_now_ms(now_ms);
        as_terminal(step, &mut terminal);
        terminal.tick(now_ms);
    }
    assert_session_shows(&mut terminal, &original);

    let (mut app, _) = demo(120, 36);
    let mut io = devices();
    let mut shell = Shell::new(&mut app, &mut io, no_signal());
    for (step, now_ms) in steps("gui.song.ron").iter().zip((1000..).step_by(1000)) {
        shell.events = as_events(step, &grid);
        shell.step(grid, now_ms);
    }

    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let (gui, terminal) = (read("gui.song.ron"), read("terminal.song.ron"));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(gui == terminal, "the two files differ");
}
