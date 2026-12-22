//! The help overlay: layout at the minimum size, gutters, cut descriptions and
//! the overflow marker.

use super::overlay::{fit, flow_columns, help, help_lines};
use super::tests::{render_buffer, rows};
use super::{MIN_HEIGHT, MIN_WIDTH};
use app_core::{Action, App, HelpGroup};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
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
    let groups = view.help.clone().expect("help is open");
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
        let overflow = out.contains(" more");
        // The overflow marker may hide later groups, never all of them.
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
        assert!(
            shown == groups.len() || overflow,
            "{screen:?}: {shown} of {} headings and no overflow marker\n{out}",
            groups.len()
        );
        assert!(out.contains("mouse") || overflow, "{screen:?}\n{out}");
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
    let groups = app.view().help.clone().expect("help is open");
    let full: Vec<&str> = groups
        .iter()
        .flat_map(|g| g.entries.iter().map(|e| e.description))
        .chain(app_core::MOUSE_HELP.iter().map(|(_, effect)| *effect))
        .collect();
    let mut cut = 0;
    for line in help_lines(&groups, 28) {
        let text = text_of(&line);
        let text = text.trim_end();
        if text.starts_with(' ') && !full.iter().any(|d| text.ends_with(d)) {
            assert!(text.ends_with('\u{2026}'), "cut mid-word: {text:?}");
            cut += 1;
        }
    }
    assert!(cut > 0, "the test must see a cut description");
}

#[test]
fn lines_over_the_capacity_end_in_a_count_of_the_rest() {
    let lines: Vec<Line> = (0..40).map(|i| Line::from(format!("line {i}"))).collect();
    let columns = flow_columns(lines.clone(), 10);
    assert_eq!(columns.len(), 3);
    let last = columns[2].last().map(text_of).unwrap();
    // 29 lines are kept and the marker stands for the other 11.
    assert!(last.contains("+11 more"), "{last}");
    assert_eq!(columns.iter().map(Vec::len).sum::<usize>(), 30);
    // A fit needs no marker.
    let fits = flow_columns(lines[..30].to_vec(), 10);
    assert!(fits.iter().flatten().all(|l| !text_of(l).contains("more")));
}

#[test]
fn an_overlong_help_shows_the_marker_on_screen() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let groups = app.view().help.clone().expect("help is open");
    let many: Vec<HelpGroup> = groups
        .iter()
        .cycle()
        .take(groups.len() * 4)
        .cloned()
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(MIN_WIDTH, MIN_HEIGHT)).unwrap();
    terminal.draw(|f| help(f, f.area(), &many)).unwrap();
    let out = rows(terminal.backend().buffer()).join("\n");
    assert!(out.contains(" more"), "{out}");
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
