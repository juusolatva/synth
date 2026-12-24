//! The help overlay: layout at the minimum size, gutters, cut descriptions,
//! scrolling, and every binding on some page.

use super::overlay::{fit, help_lines, short_chord};
use super::tests::{render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{Action, App, DEFAULT_KEYMAP_TOML, HelpGroup, HelpView, Keymap, Mode, Scope};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;

const SCREENS: [Action; 4] = [
    Action::ScreenPattern,
    Action::ScreenArrangement,
    Action::ScreenInstrument,
    Action::ScreenMixer,
];

/// The help groups of `screen` and the buffer of its overlay at `w` x `h`.
fn help_of(screen: Action, w: u16, h: u16) -> (Vec<HelpGroup>, Buffer) {
    let mut app = App::new();
    app.dispatch(screen);
    app.dispatch(Action::HelpToggle);
    let view = app.view();
    let groups = view.help.clone().expect("help is open").groups;
    (groups, render_buffer(&view, w, h))
}

fn text_of(line: &Line) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn the_help_of_every_screen_draws_at_the_minimum_size_with_its_groups() {
    for screen in SCREENS {
        let (groups, buffer) = help_of(screen, MIN_WIDTH, MIN_HEIGHT);
        let out = rows(&buffer).join("\n");
        let first = &groups[0];
        assert!(
            out.contains(&first.title()),
            "{screen:?}: no heading {}\n{out}",
            first.title()
        );
        let entry: String = first.entries[0].description.chars().take(4).collect();
        assert!(
            out.contains(&entry),
            "{screen:?}: no entry {entry:?}\n{out}"
        );
        let shown = groups.iter().filter(|g| out.contains(&g.title())).count();
        assert_eq!(shown, groups.len(), "{screen:?}: every heading\n{out}");
    }
}

#[test]
fn the_mixer_help_lists_its_entries_at_the_minimum_size() {
    let (groups, buffer) = help_of(Action::ScreenMixer, MIN_WIDTH, MIN_HEIGHT);
    let out = rows(&buffer).join("\n");
    assert!(groups.iter().any(|g| g.title().contains("mixer")));
    for needle in ["mixer", "Clear c", "Remove the"] {
        assert!(out.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn help_columns_are_separated_by_a_blank_gutter() {
    for screen in SCREENS {
        let (_, buffer) = help_of(screen, MIN_WIDTH, MIN_HEIGHT);
        // The overlay is 8 narrower and 4 shorter than the screen, with a border.
        let (left, top) = (5, 3);
        let (inner_w, inner_h) = (MIN_WIDTH - 8 - 2, MIN_HEIGHT - 4 - 2);
        let slot = inner_w / 3;
        let cells = (0..3).flat_map(|column| {
            (top..top + inner_h).flat_map(move |y| {
                [slot - 2, slot - 1].map(move |dx| (column, left + column * slot + dx, y))
            })
        });
        for (column, x, y) in cells {
            assert_eq!(
                buffer[(x, y)].symbol(),
                " ",
                "{screen:?}: column {column}, gutter cell ({x},{y})"
            );
        }
    }
}

#[test]
fn cut_descriptions_end_in_an_ellipsis() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let view = open(&app);
    let full: Vec<&str> = view
        .groups
        .iter()
        .flat_map(|g| g.entries.iter().map(|e| e.description))
        .collect();
    let mut cut = 0;
    for line in help_lines(&view, 28) {
        let text = text_of(&line);
        let text = text.trim_end();
        if text.starts_with(' ') && !full.iter().any(|d| text.ends_with(d)) {
            assert!(text.ends_with('\u{2026}'), "cut mid-word: {text:?}");
            cut += 1;
        }
    }
    assert!(cut > 0, "the test must see a cut description");
}

fn open(app: &App) -> HelpView {
    app.view().help.expect("help is open")
}

fn press(app: &mut App, chord: &str) {
    app.dispatch_key(chord.parse().unwrap());
}

/// The help open over a terminal of the minimum size.
fn help_app() -> App {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    press(&mut app, "?");
    app
}

fn screen(app: &App) -> String {
    render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT)
}

/// Every screenful of the open page, from the top to the end.
fn scrolled_through(app: &mut App) -> String {
    let mut out = screen(app);
    loop {
        let first = open(app).first;
        press(app, "j");
        if open(app).first == first {
            return out;
        }
        out.push('\n');
        out.push_str(&screen(app));
    }
}

/// The groups of each page after the first, and all that the page draws.
fn named_pages() -> Vec<(Vec<HelpGroup>, String)> {
    let mut app = help_app();
    (1..open(&app).pages)
        .map(|_| {
            press(&mut app, "tab");
            (open(&app).groups, scrolled_through(&mut app))
        })
        .collect()
}

/// The keymap's tables, as the default keymap file has them.
const TABLES: [(Mode, Scope); 13] = [
    (Mode::Normal, Scope::Global),
    (Mode::Normal, Scope::Arrangement),
    (Mode::Normal, Scope::Pattern),
    (Mode::Normal, Scope::Lane),
    (Mode::Visual, Scope::Pattern),
    (Mode::Normal, Scope::Instrument),
    (Mode::Normal, Scope::Channel),
    (Mode::Normal, Scope::Mixer),
    (Mode::Normal, Scope::MixerEditor),
    (Mode::Normal, Scope::ChannelEditor),
    (Mode::Normal, Scope::Picker),
    (Mode::Normal, Scope::Help),
    (Mode::Normal, Scope::Recover),
];

#[test]
fn every_binding_of_the_keymap_is_on_a_page_at_100x30() {
    let keymap = Keymap::default_keymap();
    let pages = named_pages();
    let mut found = 0;
    for (mode, scope) in TABLES {
        let (groups, drawn) = pages
            .iter()
            .find(|(groups, _)| groups.iter().any(|g| (g.mode, g.scope) == (mode, scope)))
            .unwrap_or_else(|| panic!("no page for {mode:?} {scope:?}"));
        let group = groups.iter().find(|g| (g.mode, g.scope) == (mode, scope));
        for (chord, action) in keymap.bindings(mode, scope) {
            let chord = chord.to_string();
            let entry = group
                .and_then(|g| g.entries.iter().find(|e| e.action == action))
                .unwrap_or_else(|| panic!("{action} is not listed for {scope:?}"));
            assert!(entry.chords.split('/').any(|c| c == chord), "{chord}");
            if scope != Scope::Channel {
                assert_eq!(entry.description, action.description());
            }
            let chords = format!(" {} ", short_chord(&entry.chords));
            assert!(
                drawn
                    .lines()
                    .any(|row| row.contains(&chords) && row.contains(entry.description)),
                "{scope:?}: {chords:?} {}\n{drawn}",
                entry.description
            );
            found += 1;
        }
    }
    let written = DEFAULT_KEYMAP_TOML
        .lines()
        .filter(|line| line.starts_with('"'))
        .count();
    assert_eq!(found, written, "a table is missing from the list");
}

#[test]
fn the_named_pages_cut_nothing_at_100x30() {
    for (groups, drawn) in named_pages() {
        assert!(!drawn.contains('\u{2026}'), "{drawn}");
        for entry in groups.iter().flat_map(|g| &g.entries) {
            let chords = short_chord(&entry.chords);
            assert!(
                drawn
                    .lines()
                    .any(|row| row.contains(&chords) && row.contains(entry.description)),
                "{chords} {}\n{drawn}",
                entry.description
            );
        }
    }
}

#[test]
fn a_long_page_scrolls_to_its_last_line_and_no_further() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    press(&mut app, "ctrl-k");
    press(&mut app, "?");
    let view = open(&app);
    assert!(view.total > view.rows, "the piano group makes here longer");
    assert!(!screen(&app).contains("capture off"));
    press(&mut app, "G");
    assert_eq!(open(&app).first, view.total - view.rows);
    let out = screen(&app);
    assert!(out.contains("capture off"), "{out}");
    let title = format!(
        "row {}-{} of {}",
        open(&app).first + 1,
        view.total,
        view.total
    );
    assert!(out.contains(&title), "{title}\n{out}");
}

#[test]
fn the_title_names_the_page_and_its_keys() {
    let mut app = help_app();
    press(&mut app, "tab");
    press(&mut app, "tab");
    let out = screen(&app);
    assert!(out.contains("Help: pattern (3/12)  row 1-26 of "), "{out}");
    assert!(out.contains("tab:page j/k:scroll esc:close"), "{out}");
}

#[test]
fn a_resize_while_the_help_is_open_keeps_the_page_full() {
    let mut app = help_app();
    press(&mut app, "tab");
    press(&mut app, "tab");
    press(&mut app, "G");
    let total = open(&app).total;
    assert_eq!(open(&app).first, total - 26);
    app.set_viewport(viewport(Rect::new(0, 0, 120, 40)));
    let view = open(&app);
    assert_eq!((view.first, view.rows), (total - 36, 36));
    let out = render_view(&app.view(), 120, 40);
    assert!(
        out.contains(&format!("row {}-{total} of {total}", total - 35)),
        "{out}"
    );
}

#[test]
fn fit_cuts_at_a_word_boundary() {
    assert_eq!(fit("short", 10), "short");
    assert_eq!(fit("hello wonderful world", 14), "hello\u{2026}");
    // The cut lands exactly between two words.
    assert_eq!(fit("hello wonderful world", 7), "hello\u{2026}");
    // The first word alone is too long: a hard cut.
    assert_eq!(fit("extraordinary thing", 6), "extra\u{2026}");
}
