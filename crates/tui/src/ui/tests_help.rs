//! The help overlay: layout at the minimum size, gutters, cut descriptions,
//! scrolling, and every binding on some page.

use super::overlay::{fit, help_lines, help_page};
use super::tests::{render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{Action, App, DEFAULT_KEYMAP_TOML, HelpGroup, HelpView, Keymap, Scope};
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
fn the_mod_pages_own_keys_are_drawn_whole_on_here() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    for chord in ["3", "m", "?"] {
        press(&mut app, chord);
    }
    let out = screen(&app);
    for text in ["Previous column", "Next column", "Clear the slot"] {
        assert!(out.contains(text), "{text}\n{out}");
    }
}

#[test]
fn help_columns_are_separated_by_a_blank_gutter() {
    for screen in SCREENS {
        let (_, buffer) = help_of(screen, MIN_WIDTH, MIN_HEIGHT);
        // The overlay is 8 narrower and 2 shorter than the screen, with a border.
        let (left, top) = (5, 2);
        let (inner_w, inner_h) = (MIN_WIDTH - 8 - 2, MIN_HEIGHT - 2 - 2);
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

/// The rows inside the overlay on a terminal of `area`.
fn inside(app: &App, area: Rect) -> Vec<String> {
    let rows = help_page(area).height;
    let (left, top) = (5, (area.height - rows) / 2);
    let buffer = render_buffer(&app.view(), area.width, area.height);
    (top..top + rows)
        .map(|y| {
            (left..area.width - left)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect()
}

/// Every line of the open page as drawn, scrolled through to its end: one
/// column after the other.
fn scrolled_through(app: &mut App) -> Vec<String> {
    let area = Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT);
    let mut out = inside(app, area);
    loop {
        let first = open(app).first;
        press(app, "j");
        if open(app).first == first {
            return column_lines(&open(app), &out);
        }
        out.extend(inside(app, area).pop());
    }
}

/// The lines of each of the page's columns in `rows`, as wide as the overlay.
fn column_lines(view: &HelpView, rows: &[String]) -> Vec<String> {
    let slot = usize::from(MIN_WIDTH - 10) / view.columns.len();
    let line = |column: usize, row: &String| row.chars().skip(column * slot).take(slot).collect();
    view.columns
        .iter()
        .enumerate()
        .flat_map(|(column, &count)| rows[..count].iter().map(move |row| line(column, row)))
        .collect()
}

/// A page after the first: what it lists and what it draws.
struct Page {
    name: &'static str,
    groups: Vec<HelpGroup>,
    rows: Vec<String>,
}

impl Page {
    /// Whether the rows under the heading `title` have one of `chords` and the
    /// whole `description`, and nothing else.
    fn draws(&self, title: &str, chords: &str, description: &str) -> bool {
        self.rows
            .iter()
            .skip_while(|row| row.trim_end() != title)
            .skip(1)
            // An entry is indented; the next heading is not.
            .take_while(|row| row.starts_with(' '))
            .any(|row| {
                row.trim()
                    .strip_prefix(chords)
                    .is_some_and(|rest| rest.starts_with(' ') && rest.trim_start() == description)
            })
    }

    /// Fails unless every entry the page lists is drawn under its heading.
    fn assert_draws_its_entries(&self) {
        for group in &self.groups {
            for entry in &group.entries {
                let chords = entry.short_chords();
                assert!(
                    self.draws(&group.title(), &chords, entry.description),
                    "{}: {chords} {}\n{:#?}",
                    group.title(),
                    entry.description,
                    self.rows
                );
            }
        }
    }
}

/// Every page after the first.
fn named_pages() -> Vec<Page> {
    let mut app = help_app();
    (1..open(&app).pages)
        .map(|_| {
            press(&mut app, "tab");
            let view = open(&app);
            Page {
                name: view.page,
                groups: view.groups,
                rows: scrolled_through(&mut app),
            }
        })
        .collect()
}

/// The pages whose groups are not keymap tables, though they have the same
/// headings.
const TEXT_PAGES: [&str; 3] = ["piano and insert", "commands", "mouse"];

/// The page and group that list the keymap table `name`, as `mode.scope`.
fn table_page<'a>(pages: &'a [Page], name: &str) -> Option<(&'a Page, &'a HelpGroup)> {
    pages
        .iter()
        .filter(|page| !TEXT_PAGES.contains(&page.name))
        .flat_map(|page| page.groups.iter().map(move |group| (page, group)))
        .find(|(_, group)| format!("{}.{}", group.mode.name(), group.scope.name()) == name)
}

/// The names of the tables of a keymap file.
fn tables(keymap: &str) -> impl Iterator<Item = &str> {
    keymap
        .lines()
        .filter_map(|line| line.strip_prefix('[')?.split(']').next())
}

/// The tables of `keymap` that no page lists.
fn unshown_tables<'a>(keymap: &'a str, pages: &[Page]) -> Vec<&'a str> {
    tables(keymap)
        .filter(|name| table_page(pages, name).is_none())
        .collect()
}

/// Fails unless the page draws the chord and description of every binding in
/// `group`'s table; returns how many it has.
fn assert_draws_bindings(page: &Page, group: &HelpGroup) -> usize {
    let bindings = Keymap::default_keymap().bindings(group.mode, group.scope);
    for (chord, action) in &bindings {
        let chord = chord.to_string();
        let entry = group
            .entries
            .iter()
            .find(|e| e.action == *action && e.chords.split('/').any(|c| c == chord))
            .unwrap_or_else(|| panic!("{chord} {action} is not listed for {:?}", group.scope));
        // The Channel and Mod pages word their own tables.
        if !matches!(group.scope, Scope::Channel | Scope::Matrix) {
            assert_eq!(entry.description, action.description());
        }
        let chords = entry.short_chords();
        assert!(
            page.draws(&group.title(), &chords, entry.description),
            "{:?}: {chords} {}\n{:#?}",
            group.scope,
            entry.description,
            page.rows
        );
    }
    bindings.len()
}

#[test]
fn every_binding_of_the_keymap_is_on_a_page_at_100x30() {
    let pages = named_pages();
    assert_eq!(
        unshown_tables(DEFAULT_KEYMAP_TOML, &pages),
        Vec::<&str>::new()
    );
    let found: usize = tables(DEFAULT_KEYMAP_TOML)
        .filter_map(|name| table_page(&pages, name))
        .map(|(page, group)| assert_draws_bindings(page, group))
        .sum();
    assert!(found > 0, "no binding was looked for");
}

#[test]
fn a_table_no_page_lists_is_found() {
    let extra = format!("{DEFAULT_KEYMAP_TOML}\n[visual.mixer]\n\"x\" = \"noop\"\n");
    assert_eq!(unshown_tables(&extra, &named_pages()), ["visual.mixer"]);
}

#[test]
fn every_row_of_the_named_pages_is_drawn_whole_at_100x30() {
    let pages = named_pages();
    for page in &pages {
        assert!(!page.rows.iter().any(|row| row.contains('\u{2026}')));
        page.assert_draws_its_entries();
    }
}

#[test]
fn the_help_says_how_a_string_bends() {
    let pages = named_pages();
    let rows: Vec<&str> = pages
        .iter()
        .flat_map(|page| &page.rows)
        .filter_map(|row| row.trim().strip_prefix("Bend, slide"))
        .map(str::trim)
        .collect();
    assert_eq!(
        rows,
        [
            "String: overlap notes with Glide",
            "set Legato on and Voices to 1"
        ]
    );
}

/// The rows of the letter keys: piano, then Insert.
const LETTER_KEYS: [&[&str]; 2] = [
    &[
        "a s d f g h j",
        "w e t y u",
        "k o l p ; '",
        "z/x",
        "a s d ... '",
        "esc",
        "AltGr",
        "Caps Lock",
    ],
    &[
        "a s d ... '",
        "A S D ...",
        "backspace",
        "arrows",
        "z/x",
        "esc",
    ],
];

#[test]
fn every_letter_key_row_is_on_the_piano_and_insert_page() {
    let pages = named_pages();
    let page = pages.iter().find(|p| p.name == "piano and insert");
    let listed: Vec<Vec<&str>> = page
        .expect("the page")
        .groups
        .iter()
        .map(|g| g.entries.iter().map(|e| e.chords.as_str()).collect())
        .collect();
    assert_eq!(listed, LETTER_KEYS);
}

#[test]
fn every_page_scrolls_from_its_top_to_its_end() {
    let mut app = help_app();
    for _ in 0..open(&app).pages {
        let view = open(&app);
        let max = view.total.saturating_sub(view.rows);
        for (key, first) in [("k", 0), ("G", max), ("j", max), ("g", 0)] {
            press(&mut app, key);
            assert_eq!(open(&app).first, first, "{} after {key}", view.page);
        }
        press(&mut app, "tab");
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
    press(&mut app, "shift-tab");
    let out = screen(&app);
    assert!(out.contains("Help: mouse (14/14)  row 1-26 of "), "{out}");
    assert!(out.contains("tab:page j/k:scroll esc:close"), "{out}");
}

#[test]
fn the_title_of_a_page_that_fits_counts_the_rows_drawn() {
    for height in [MIN_HEIGHT, 40] {
        let area = Rect::new(0, 0, MIN_WIDTH, height);
        let mut app = App::new();
        app.set_viewport(viewport(area));
        press(&mut app, "?");
        let view = open(&app);
        assert!(view.total <= view.rows, "here fits at {height} rows");
        let drawn = inside(&app, area)
            .iter()
            .rposition(|row| !row.trim().is_empty())
            .map_or(0, |last| last + 1);
        let title = format!("row 1-{drawn} of {drawn} ");
        let out = render_view(&app.view(), area.width, area.height);
        assert!(out.contains(&title), "{title}\n{out}");
    }
}

/// The help open on its last page, the longest, scrolled to the end.
fn mouse_page_end() -> App {
    let mut app = help_app();
    press(&mut app, "shift-tab");
    press(&mut app, "G");
    app
}

#[test]
fn a_taller_terminal_keeps_the_page_full() {
    let mut app = mouse_page_end();
    let total = open(&app).total;
    assert_eq!(open(&app).first, total - 26);
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, 36)));
    let view = open(&app);
    assert_eq!((view.first, view.rows), (total - 32, 32));
    let out = render_view(&app.view(), MIN_WIDTH, 36);
    assert!(
        out.contains(&format!("row {}-{total} of {total}", total - 31)),
        "{out}"
    );
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    let view = open(&app);
    assert_eq!(
        (view.first, view.rows),
        (total - 32, 26),
        "the place is kept"
    );
}

#[test]
fn a_wider_terminal_shares_the_page_out_over_more_columns() {
    let mut app = mouse_page_end();
    assert_eq!(open(&app).columns.len(), 1);
    app.set_viewport(viewport(Rect::new(0, 0, 190, MIN_HEIGHT)));
    let view = open(&app);
    assert_eq!((view.columns.len(), view.first), (3, 0));
    let out = render_view(&app.view(), 190, MIN_HEIGHT);
    for group in &view.groups {
        assert!(out.contains(&group.title()), "{}\n{out}", group.title());
    }
}

/// Fails unless each column begins with a group's heading.
fn assert_starts_columns_at_headings(view: &HelpView) {
    let mut lines = help_lines(view, 60).into_iter();
    for &count in &view.columns {
        let column: Vec<Line> = lines.by_ref().take(count).collect();
        let top = text_of(&column[0]);
        assert!(
            view.groups.iter().any(|g| g.title() == top),
            "{}: {top}",
            view.page
        );
    }
}

#[test]
fn every_page_fits_uncut_in_a_window_of_a_1080p_display() {
    // About 190 columns; a little less, so that a wider font fits too.
    let area = Rect::new(0, 0, 180, 40);
    let mut app = help_app();
    app.set_viewport(viewport(area));
    for _ in 0..open(&app).pages {
        let view = open(&app);
        let out = inside(&app, area).join("\n");
        assert!(view.total <= view.rows, "{}\n{out}", view.page);
        assert_starts_columns_at_headings(&view);
        assert!(!out.contains('\u{2026}'), "{}\n{out}", view.page);
        for entry in view.groups.iter().flat_map(|g| &g.entries) {
            let chords = entry.short_chords();
            assert!(out.contains(&chords), "{chords}\n{out}");
            assert!(out.contains(entry.description), "{chords}\n{out}");
        }
        press(&mut app, "tab");
    }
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
