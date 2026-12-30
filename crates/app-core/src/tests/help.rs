//! The help overlay's pages: their order, what they list, scrolling, the
//! title and the wheel.

use super::press;
use crate::commands::COMMANDS;
use crate::{
    App, Button, CellRect, HELP_GUTTER, HelpGroup, HelpView, Modifiers, Pointer, PointerKind,
    Scope, Viewport, Wheel,
};

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..PLAIN
};
const ALT: Modifiers = Modifiers { alt: true, ..PLAIN };

/// An app with the help open over a page of `rows` rows.
fn help_app(rows: u16) -> App {
    let mut app = App::new();
    app.set_viewport(sized(rows));
    press(&mut app, "?");
    app
}

fn sized(help_rows: u16) -> Viewport {
    Viewport {
        help_rows,
        ..Viewport::default()
    }
}

fn open(app: &App) -> HelpView {
    app.view().help.expect("the help is open")
}

/// Opens the page called `name`.
fn turn_to(app: &mut App, name: &str) {
    for _ in 0..open(app).pages {
        if open(app).page == name {
            return;
        }
        press(app, "tab");
    }
    panic!("no page {name}");
}

/// The groups of every page but the first, as `?` shows them now.
fn named_pages(app: &mut App) -> Vec<Vec<HelpGroup>> {
    press(app, "?");
    let pages = (1..open(app).pages)
        .map(|_| {
            press(app, "tab");
            open(app).groups
        })
        .collect();
    press(app, "esc");
    pages
}

fn wheel(app: &mut App, wheel: Wheel, mods: Modifiers) {
    app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(wheel),
        col: 10,
        row: 10,
        mods,
        within: None,
    });
}

#[test]
fn the_pages_turn_both_ways_around_the_end() {
    let mut app = help_app(26);
    let mut names = Vec::new();
    for number in 1..=open(&app).pages {
        let view = open(&app);
        assert_eq!(view.number, number);
        names.push(view.page);
        press(&mut app, if number % 2 == 0 { "l" } else { "tab" });
    }
    assert_eq!(
        names,
        [
            "here",
            "global",
            "pattern",
            "arrangement",
            "automation",
            "instrument",
            "matrix",
            "channel",
            "mixer",
            "insert editor",
            "piano and insert",
            "overlays",
            "commands",
            "mouse",
        ]
    );
    assert_eq!(open(&app).page, "here", "tab goes round");
    press(&mut app, "shift-tab");
    assert_eq!(open(&app).page, "mouse");
    press(&mut app, "h");
    assert_eq!(open(&app).page, "commands");
    press(&mut app, "right");
    press(&mut app, "left");
    assert_eq!(open(&app).page, "commands");
}

#[test]
fn a_named_page_is_the_same_in_every_state() {
    let plain = named_pages(&mut App::new());
    let mut channel = super::pointer_channel::editing();
    assert_eq!(named_pages(&mut channel), plain, "a pad's insert editor");
    let mut lane = App::new();
    press(&mut lane, "t");
    assert_eq!(named_pages(&mut lane), plain, "the velocity lane");
    let mut piano = App::new();
    press(&mut piano, "ctrl-k");
    assert_eq!(named_pages(&mut piano), plain, "piano mode");
}

#[test]
fn a_page_of_one_table_lists_it_whole_with_its_own_texts() {
    let mut app = help_app(26);
    turn_to(&mut app, "channel");
    let channel = open(&app).groups;
    assert_eq!(channel[0].scope, Scope::Channel);
    let texts: Vec<_> = channel[0].entries.iter().map(|e| e.description).collect();
    assert!(texts.contains(&"Bypass the effect"), "{texts:?}");
    turn_to(&mut app, "insert editor");
    let tables: Vec<_> = open(&app).groups.iter().map(|g| g.scope).collect();
    assert_eq!(tables, [Scope::MixerEditor, Scope::ChannelEditor]);
    turn_to(&mut app, "global");
    let global = open(&app).groups;
    // The Pattern screen is behind, which "here" filters by.
    assert!(global[0].entries.iter().any(|e| e.chords == "esc"));
}

#[test]
fn the_mod_page_has_the_keys_it_shares_with_sound_in_its_own_words() {
    let mut app = help_app(26);
    turn_to(&mut app, "matrix");
    let groups = open(&app).groups;
    let rows: Vec<_> = groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .map(|e| (e.chords.as_str(), e.description))
        .collect();
    for row in [
        ("enter", "Pick a name or type %"),
        ("A", "Automate the amount"),
        ("m", "Back to Sound"),
        ("[", "Previous column"),
        ("]", "Next column"),
        ("backspace/delete/x", "Clear the slot"),
        ("K", "Next pad or octave up"),
        ("J", "Previous pad or octave"),
        ("p", "Choose the sound"),
        ("{", "Previous pattern"),
        ("}", "Next pattern"),
        ("piano mode", "up/down slot, left/right change"),
        ("piano mode", "[ ] column, bksp clears"),
    ] {
        assert!(rows.contains(&row), "{row:?} in {rows:?}");
    }
    turn_to(&mut app, "instrument");
    let notes: Vec<_> = open(&app).groups[0]
        .entries
        .iter()
        .rev()
        .take(2)
        .map(|e| (e.chords.clone(), e.description))
        .collect();
    let unison = [
        ("Uni spread".to_owned(), "and big chords cost the most"),
        ("Unison".to_owned(), "more voices, more work: costs CPU"),
    ];
    assert_eq!(notes, unison);
    let view = open(&app);
    let rows: Vec<_> = view.groups[0]
        .entries
        .iter()
        .map(|e| (e.chords.as_str(), e.description))
        .collect();
    for row in [
        ("Ride, Crash", "only velocity, pan and trim"),
        ("Cymbal tone", "use an EQ on the Channel page"),
    ] {
        assert!(rows.contains(&row), "{row:?} in {rows:?}");
    }
}

#[test]
fn here_on_the_mod_page_names_what_the_keys_do_there() {
    let mut app = help_app(26);
    press(&mut app, "?");
    for chord in ["3", "m", "?"] {
        press(&mut app, chord);
    }
    let view = open(&app);
    assert_eq!(view.page, "here");
    let texts: Vec<_> = view
        .groups
        .iter()
        .flat_map(|g| g.entries.iter().map(|e| e.description))
        .collect();
    assert!(texts.contains(&"Next slot"), "{texts:?}");
    assert!(!texts.contains(&"Next parameter"), "{texts:?}");
    for own in ["Previous column", "Next column", "Clear the slot"] {
        assert!(texts.contains(&own), "{own} in {texts:?}");
    }
}

#[test]
fn the_commands_page_lists_every_command() {
    let mut app = help_app(26);
    turn_to(&mut app, "commands");
    let groups = open(&app).groups;
    let listed: Vec<_> = groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .map(|e| (e.chords.as_str(), e.description))
        .collect();
    assert_eq!(listed, COMMANDS);
}

#[test]
fn here_has_three_columns_and_ends_in_the_mouse() {
    for rows in [10, 26, 60] {
        let view = open(&help_app(rows));
        assert_eq!(view.columns.len(), 3, "{rows} rows");
        assert_eq!(view.columns.iter().sum::<usize>(), lines(&view));
        assert_eq!(view.groups.last().unwrap().scope, Scope::Mouse);
    }
    let low = open(&help_app(26));
    assert_eq!(low.total, lines(&low).div_ceil(3), "shared out evenly");
}

/// The lines of the open page: its headings and entries.
fn lines(view: &HelpView) -> usize {
    view.groups.iter().map(|g| 1 + g.entries.len()).sum()
}

/// An app with the help open on a page `cols` cells wide.
fn wide_app(cols: u16) -> App {
    let mut app = help_app(26);
    app.set_viewport(Viewport {
        help_cols: cols,
        ..sized(26)
    });
    app
}

#[test]
fn a_named_page_has_no_more_columns_than_fit_uncut() {
    let mut app = wide_app(1);
    turn_to(&mut app, "mouse");
    let widest = open(&app).groups.iter().map(HelpGroup::width).max();
    let slot = u16::try_from(widest.unwrap()).unwrap() + HELP_GUTTER;
    for (cols, columns) in [
        (1, 1),
        (2 * slot - 1, 1),
        (2 * slot, 2),
        (3 * slot - 1, 2),
        (3 * slot, 3),
        (9 * slot, 3),
    ] {
        app.set_viewport(Viewport {
            help_cols: cols,
            ..sized(26)
        });
        assert_eq!(open(&app).columns.len(), columns, "{cols} cells");
    }
}

#[test]
fn the_columns_of_every_page_hold_all_its_lines_and_end_in_no_heading() {
    for cols in [90, 130, 180, 300] {
        let mut app = wide_app(cols);
        for _ in 0..open(&app).pages {
            let view = open(&app);
            let what = format!("{} at {cols}: {:?}", view.page, view.columns);
            assert_eq!(view.columns.iter().sum::<usize>(), lines(&view), "{what}");
            assert_eq!(view.columns.iter().max(), Some(&view.total), "{what}");
            let headings: Vec<bool> = view
                .groups
                .iter()
                .flat_map(|g| (0..=g.entries.len()).map(|line| line == 0))
                .collect();
            let mut foot = 0;
            for count in &view.columns {
                foot += count;
                assert!(!headings[foot - 1], "{what}");
            }
            press(&mut app, "tab");
        }
    }
}

#[test]
fn the_page_scrolls_by_line_half_page_and_to_its_ends() {
    let mut app = help_app(10);
    turn_to(&mut app, "pattern");
    let view = open(&app);
    assert_eq!((view.first, view.rows), (0, 10));
    let max = view.total - view.rows;
    for (key, first) in [
        ("k", 0),
        ("j", 1),
        ("down", 2),
        ("up", 1),
        ("ctrl-d", 6),
        ("ctrl-u", 1),
        ("G", max),
        ("j", max),
        ("ctrl-d", max),
        ("g", 0),
        ("ctrl-u", 0),
    ] {
        press(&mut app, key);
        assert_eq!(open(&app).first, first, "after {key}");
    }
}

#[test]
fn a_page_that_fits_does_not_scroll() {
    let mut app = help_app(200);
    press(&mut app, "j");
    press(&mut app, "G");
    assert_eq!(open(&app).first, 0);
}

#[test]
fn a_new_page_and_a_reopened_help_start_at_the_top() {
    let mut app = help_app(5);
    press(&mut app, "j");
    press(&mut app, "tab");
    assert_eq!(open(&app).first, 0);
    press(&mut app, "j");
    press(&mut app, "q");
    assert!(app.view().help.is_none());
    press(&mut app, "?");
    let view = open(&app);
    assert_eq!((view.page, view.first), ("here", 0));
}

#[test]
fn a_resize_brings_the_scroll_back_inside_the_page() {
    let mut app = help_app(10);
    turn_to(&mut app, "mixer");
    press(&mut app, "G");
    let total = open(&app).total;
    app.set_viewport(sized(20));
    assert_eq!(open(&app).first, total - 20);
    // The stored position was clamped too, not only the one drawn.
    app.set_viewport(sized(10));
    assert_eq!(open(&app).first, total - 20);
}

#[test]
fn the_title_names_the_page_the_rows_and_the_keys() {
    let mut app = help_app(10);
    turn_to(&mut app, "pattern");
    press(&mut app, "j");
    let view = open(&app);
    assert_eq!(
        view.title(),
        format!(
            "Help: pattern (3/14)  row 2-11 of {}  tab:page j/k:scroll esc:close",
            view.total
        )
    );
    app.set_viewport(sized(200));
    let view = open(&app);
    let shown = format!("row 1-{0} of {0}", view.total);
    assert!(view.title().contains(&shown), "{}", view.title());
}

#[test]
fn the_status_line_names_the_keys_of_the_help() {
    let mut app = help_app(26);
    app.set_viewport(Viewport {
        body: CellRect::new(0, 4, 100, 25),
        ..sized(26)
    });
    let status = app.view().status;
    assert!(status.contains("?:close help"), "{status}");
    assert!(status.contains("j/k:scroll"), "{status}");
}

#[test]
fn the_wheel_scrolls_the_help_as_the_keys_do() {
    let mut keys = help_app(10);
    let mut mouse = help_app(10);
    for _ in 0..3 {
        press(&mut keys, "j");
    }
    wheel(&mut mouse, Wheel::Down, PLAIN);
    assert_eq!(open(&mouse).first, 3);
    assert_eq!(open(&mouse), open(&keys));
    wheel(&mut mouse, Wheel::Up, PLAIN);
    assert_eq!(open(&mouse).first, 0);
}

#[test]
fn the_help_ignores_every_other_pointer_input() {
    let mut app = help_app(10);
    let before = app.view();
    wheel(&mut app, Wheel::Right, PLAIN);
    wheel(&mut app, Wheel::Down, CTRL);
    wheel(&mut app, Wheel::Down, ALT);
    for kind in [
        PointerKind::Down(Button::Left),
        PointerKind::Drag(Button::Left),
        PointerKind::Up(Button::Left),
    ] {
        app.dispatch_pointer(Pointer {
            kind,
            col: 10,
            row: 10,
            mods: PLAIN,
            within: None,
        });
    }
    assert_eq!(app.view(), before);
    app.set_mouse(false);
    wheel(&mut app, Wheel::Down, PLAIN);
    assert_eq!(open(&app).first, 0, "the mouse is off");
}
