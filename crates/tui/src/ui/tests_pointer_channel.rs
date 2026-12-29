//! The Channel page's pointer hit-test against the rendered screen (M13b):
//! the page names, pad arrows, marks, bars and the editor's `[x]`, `state`
//! and parameter rows hit where the renderer draws them.

use super::tests::{render_buffer, rows};
use super::tests_pointer_common::{Size, T100, T120, viewport_for};
use app_core::{
    App, BAR_CELLS, ChannelRow, InstGeom, InstPage, KeyChord, RowPart, Target, hit_inst,
};

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        app.dispatch_key(chord.parse::<KeyChord>().unwrap());
    }
}

/// The Snare's Channel page with a compressor, a bypassed EQ, a post and a
/// pre send, the selection on the level.
fn snare(size: Size) -> App {
    let mut app = App::new();
    app.set_viewport(viewport_for(size));
    keys(&mut app, "3 p");
    keys(&mut app, &"j ".repeat(40));
    keys(&mut app, "enter J J J J K f");
    keys(&mut app, "i j j enter i enter b R R S enter S enter p");
    keys(&mut app, &"k ".repeat(12));
    app
}

/// The rendered screen and what each of its cells hits.
struct Screen {
    lines: Vec<Vec<char>>,
    app: App,
    size: Size,
}

impl Screen {
    fn new(app: App, size: Size) -> Self {
        let buffer = render_buffer(&app.view(), size.w, size.h);
        let lines = rows(&buffer).iter().map(|r| r.chars().collect()).collect();
        Self { lines, app, size }
    }

    fn hit(&self, at: (u16, u16)) -> Option<Target> {
        let geom = InstGeom::new(viewport_for(self.size).body);
        hit_inst(&geom, &self.app.view().instrument.unwrap(), at)
    }

    /// Where `needle` first starts on a line that holds `line`.
    fn find(&self, line: &str, needle: &str) -> (u16, u16) {
        let needle: Vec<char> = needle.chars().collect();
        let found = self.lines.iter().enumerate().find_map(|(y, chars)| {
            let text: String = chars.iter().collect();
            let x = chars.windows(needle.len()).position(|w| w == needle)?;
            text.contains(line).then_some((x, y))
        });
        let (x, y) = found.unwrap_or_else(|| panic!("{needle:?} on {line:?} not drawn"));
        (u16::try_from(x).unwrap(), u16::try_from(y).unwrap())
    }

    /// Every cell of the word `needle` on `line` hits `target`, and the cell
    /// before it does not.
    fn assert_word(&self, line: &str, needle: &str, target: Target) {
        let (x, y) = self.find(line, needle);
        for dx in 0..u16::try_from(needle.chars().count()).unwrap() {
            assert_eq!(self.hit((x + dx, y)), Some(target), "{needle} +{dx}");
        }
        assert_ne!(self.hit((x - 1, y)), Some(target), "before {needle}");
    }

    /// Each page name, with the cell its bracket takes while it is shown,
    /// hits its page; the columns between the names hit nothing.
    fn assert_page_names(&self, names: [&str; 3]) {
        for (needle, page) in names.into_iter().zip(InstPage::ALL) {
            let (x, y) = self.find("Channel*", needle);
            let end = x + u16::try_from(needle.len()).unwrap();
            for col in x..end {
                let target = Target::PageName { page };
                assert_eq!(self.hit((col, y)), Some(target), "{needle} at {col}");
            }
            if page != InstPage::Channel {
                assert_eq!(self.hit((end, y)), None, "after {needle}");
            }
        }
    }

    /// The eight cells of the bar on `line` hit their own numbers.
    fn assert_bar(&self, line: &str, target: impl Fn(u8) -> Target) {
        let (_, y) = self.find(line, line);
        let chars = &self.lines[usize::from(y)];
        let glyphs: Vec<u16> = (0..self.size.w)
            .filter(|&x| matches!(chars[usize::from(x)], '\u{2588}' | '\u{2591}'))
            .take(BAR_CELLS)
            .collect();
        assert_eq!(glyphs.len(), BAR_CELLS, "{line}");
        for (cell, x) in (0u8..).zip(glyphs) {
            assert_eq!(self.hit((x, y)), Some(target(cell)), "{line} cell {cell}");
        }
    }
}

fn part(row: ChannelRow, part: RowPart) -> Target {
    Target::ChannelRow { row, part }
}

#[test]
fn the_names_and_arrows_hit_where_they_are_drawn() {
    for size in [T100, T120] {
        let screen = Screen::new(snare(size), size);
        screen.assert_word("pad Snare", "<", Target::PadArrow { next: false });
        screen.assert_word("pad Snare", ">", Target::PadArrow { next: true });
        screen.assert_page_names([" Sound ", " Mod ", "[Channel*]"]);
        let mut app = snare(size);
        keys(&mut app, "f");
        Screen::new(app, size).assert_page_names(["[Sound]", " Mod ", " Channel*"]);
    }
}

#[test]
fn the_rows_marks_and_bars_hit_where_they_are_drawn() {
    for size in [T100, T120] {
        let screen = Screen::new(snare(size), size);
        let (first, second) = (ChannelRow::Insert(0), ChannelRow::Insert(1));
        screen.assert_word("1 Compressor", "on", part(first, RowPart::Bypass));
        screen.assert_word("2 EQ", "bypassed", part(second, RowPart::Bypass));
        screen.assert_word("1 Compressor", "x", part(first, RowPart::Remove));
        let (post, pre) = (ChannelRow::Send(0), ChannelRow::Send(1));
        screen.assert_word("Reverb 1 ", "post", part(post, RowPart::Tap));
        screen.assert_word("Reverb 2 ", "pre", part(pre, RowPart::Tap));
        screen.assert_word("Reverb 2 ", "x", part(pre, RowPart::Remove));
        screen.assert_word("Mute", "Mute", part(ChannelRow::Mute, RowPart::Body));
        let add = part(ChannelRow::AddInsert, RowPart::Body);
        screen.assert_word("+ add effect", "+ add effect", add);
        let bar = |row| move |cell| part(row, RowPart::Bar(cell));
        screen.assert_bar("Level after effects", bar(ChannelRow::Level));
        screen.assert_bar("Pan after effects", bar(ChannelRow::Pan));
        screen.assert_bar("Reverb 1 ", bar(post));
        // Headers hit nothing.
        for header in ["LEVEL", "EFFECTS", "SENDS"] {
            assert_eq!(screen.hit(screen.find(header, header)), None, "{header}");
        }
    }
}

/// Characters two cells and no cell wide do not shift the rest of the row.
#[test]
fn a_send_to_a_wide_named_return_hits_where_it_is_drawn() {
    for name in [
        "\u{9f13} Room",
        "\u{9f13}".repeat(20).as_str(),
        "Cafe\u{301}",
    ] {
        let mut app = snare(T100);
        keys(&mut app, ":");
        for c in format!("returnname {name}").chars() {
            app.dispatch_key(KeyChord::char(c));
        }
        keys(&mut app, "enter");
        let screen = Screen::new(app, T100);
        let send = |p| part(ChannelRow::Send(1), p);
        screen.assert_word(" pre ", "pre", send(RowPart::Tap));
        screen.assert_word(" pre ", "x", send(RowPart::Remove));
        screen.assert_bar(" pre ", |cell| send(RowPart::Bar(cell)));
    }
}

#[test]
fn the_editor_hits_where_it_is_drawn() {
    for size in [T100, T120] {
        let mut app = snare(size);
        keys(&mut app, "j j j j e");
        let screen = Screen::new(app, size);
        screen.assert_word("[x]", "[x]", Target::EditorClose);
        screen.assert_word("state", "state", Target::EditorState);
        let row = |index| Target::EditorRow { index };
        screen.assert_word("Threshold", "Threshold", row(0));
        screen.assert_word("Ratio", "Ratio", row(1));
        let bar = |cell| Target::EditorBar { index: 0, cell };
        let (x, y) = screen.find("Threshold", "Threshold");
        // The list's own bars come first on the line: look past them.
        let glyphs: Vec<u16> = (x..size.w)
            .filter(|&x| {
                matches!(
                    screen.lines[usize::from(y)][usize::from(x)],
                    '\u{2588}' | '\u{2591}'
                )
            })
            .collect();
        assert_eq!(glyphs.len(), BAR_CELLS);
        for (cell, x) in (0u8..).zip(glyphs) {
            assert_eq!(screen.hit((x, y)), Some(bar(cell)));
        }
    }
}
