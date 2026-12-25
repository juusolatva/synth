//! The Mod page rendered into a `TestBackend`.

use super::tests::{assert_named_colours, assert_shows, render_buffer, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{App, InstGeom, InstPage, KeyChord, ModCell, ModField, Target, hit_inst};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

const SIZES: [(u16, u16); 2] = [(MIN_WIDTH, MIN_HEIGHT), (190, 40)];

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        app.dispatch_key(chord.parse::<KeyChord>().unwrap());
    }
}

fn mod_page() -> App {
    let mut app = App::new();
    keys(&mut app, "3 m");
    app
}

fn draw(app: &mut App, (w, h): (u16, u16)) -> Buffer {
    app.set_viewport(viewport(Rect::new(0, 0, w, h)));
    render_buffer(&app.view(), w, h)
}

fn text(buffer: &Buffer) -> String {
    rows(buffer).join("\n")
}

/// The text of the reversed cells below the tabs, line by line.
fn reversed(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    (4..area.height - 1)
        .map(|y| {
            (0..area.width)
                .filter(|&x| buffer[(x, y)].modifier.contains(Modifier::REVERSED))
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn the_table_the_sentence_and_the_fixed_routings_are_all_drawn() {
    for size in SIZES {
        let mut app = mod_page();
        // Slot 8: Filter env moves Osc 1 pitch, all the way, scaled by itself.
        keys(
            &mut app,
            "j j j j j j j l l l l ] l l ] enter - 1 0 0 enter",
        );
        keys(&mut app, "] l l l l");
        let buffer = draw(&mut app, size);
        let out = text(&buffer);
        assert_shows(
            &out,
            &[
                " Sound  [Mod]  Channel ",
                "#  From        To",
                "Amount",
                "Scaled by",
                "8  Filter env  Osc 1 pitch   -100.0 % \u{2591}",
                "Filter env",
                "Slot 8: Filter env moves Osc 1 pitch by up to -12.00 semitones, scaled by Filter env.",
                "Always on (section MOD of the Sound page)",
                "Filter env moves Cutoff by 2.00 oct",
                "Velocity moves Cutoff by 1.00 oct",
                "m:sound  j/k:slot  [/]:column  h/l:change",
            ],
        );
        for number in 1..=8 {
            assert!(
                out.contains(&format!("\u{2502}  {number}  ")),
                "{number}\n{out}"
            );
        }
        assert!(!out.contains("FILTER  20 Hz"), "no plots\n{out}");
        assert_named_colours(&buffer);
        assert_eq!(reversed(&buffer)[0].trim_end(), "Filter env", "{out}");
        // With a lane the sentence takes a second line at 100 columns.
        keys(&mut app, "[ A 3");
        let out = text(&draw(&mut app, size));
        let at = |needle| out.lines().position(|l| l.contains(needle)).expect(needle);
        let wrapped = usize::from(size.0 == MIN_WIDTH);
        assert_eq!(at("automated.") - at("Slot 8:"), wrapped, "{out}");
    }
}

#[test]
fn an_automated_amount_and_a_dead_slot_are_shown() {
    for size in SIZES {
        let mut app = mod_page();
        // LFO 1 moves LFO 1 rate while LFO 1 is synced, with a lane.
        keys(&mut app, "m");
        for _ in 0..80 {
            let view = app.view().instrument.unwrap();
            if view.rows[view.selected].label == "Sync" {
                break;
            }
            keys(&mut app, "j");
        }
        keys(&mut app, "l m l ]");
        keys(&mut app, &"l ".repeat(14));
        keys(&mut app, "] l A 3");
        let out = text(&draw(&mut app, size));
        assert_shows(
            &out,
            &[
                "LFO 1       LFO 1 rate       5.0 % ",
                "LFO 1 rate has no effect while LFO 1 is synced",
                "by up to 0.20 octaves. The amount is automated.",
            ],
        );
        let line = out.lines().find(|l| l.contains("LFO 1 rate  ")).unwrap();
        assert!(line.contains("\u{2591} A "), "{line}");
    }
}

#[test]
fn an_empty_slot_with_a_lane_fits_in_two_lines() {
    for size in SIZES {
        let mut app = mod_page();
        keys(&mut app, "l ] l l ] A 3 x");
        let out = text(&draw(&mut app, size));
        let at = |needle| out.lines().position(|l| l.contains(needle)).expect(needle);
        let wrapped = usize::from(size.0 == MIN_WIDTH);
        assert_eq!(at("automated.") - at("Slot 1 is empty"), wrapped, "{out}");
    }
}

#[test]
fn a_ride_has_no_fixed_routings_to_show() {
    for size in SIZES {
        let mut app = App::new();
        // A kit, and its last pad.
        keys(&mut app, "3 p");
        keys(&mut app, &"j ".repeat(20));
        keys(&mut app, "enter K K K K K m");
        let out = text(&draw(&mut app, size));
        assert_shows(
            &out,
            &["pad Ride", "[Mod]", "Mod slots do nothing on this sound"],
        );
        assert!(!out.contains("Always on"), "{out}");
    }
}

#[test]
fn a_drum_pad_and_piano_mode_show_the_same_table() {
    for size in SIZES {
        let mut app = mod_page();
        keys(&mut app, "p");
        keys(&mut app, &"j ".repeat(20));
        keys(&mut app, "enter ctrl-k down ] ]");
        let buffer = draw(&mut app, size);
        let out = text(&buffer);
        assert_shows(
            &out,
            &["pad ", "kit ", "[Mod]", "Slot 2 is empty", "Always on"],
        );
        assert_eq!(reversed(&buffer).len(), 1, "{out}");
        assert!(reversed(&buffer)[0].starts_with("   0.0 % "), "{out}");
    }
}

#[test]
fn the_page_names_are_hit_and_the_table_is_not_a_list() {
    for size in SIZES {
        let mut app = mod_page();
        let buffer = draw(&mut app, size);
        let view = app.view().instrument.unwrap();
        let geom = InstGeom::new(super::cell_rect(super::areas(buffer.area).body));
        for page in InstPage::ALL {
            let name = geom.page_name(page);
            let hit = hit_inst(&geom, &view, (name.x, name.y));
            assert_eq!(hit, Some(Target::PageName { page }));
        }
        let cell = geom.matrix().cell(ModCell {
            slot: 2,
            field: ModField::From,
        });
        let at = ModCell {
            slot: 2,
            field: ModField::From,
        };
        let hit = hit_inst(&geom, &view, (cell.x, cell.y));
        assert_eq!(hit, Some(Target::ModCell { cell: at }));
        let line: String = (0..cell.w)
            .map(|dx| buffer[(cell.x + dx, cell.y)].symbol())
            .collect();
        assert_eq!(line.trim_end(), "-", "drawn where the geometry says");
    }
}

#[test]
fn a_changed_cell_is_bold() {
    for size in SIZES {
        let mut app = mod_page();
        // A source and a destination in slot 1, then off it.
        keys(&mut app, "l ] l j");
        let buffer = draw(&mut app, size);
        let geom = InstGeom::new(super::cell_rect(super::areas(buffer.area).body));
        let bold = ModField::ALL.map(|field| {
            let cell = geom.matrix().cell(ModCell { slot: 0, field });
            buffer[(cell.x, cell.y)].modifier.contains(Modifier::BOLD)
        });
        assert_eq!(bold, [true, true, false, false]);
    }
}
