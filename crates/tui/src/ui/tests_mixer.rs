//! The Mixer screen rendered into a `TestBackend` (M12 S10).

use super::overlay::help_lines;
use super::tests::{assert_named_colours, assert_shows, render_view};
use super::tests_pointer_common::{BODY_Y, Probe, Size, T100, T120};
use super::{MIN_HEIGHT, MIN_WIDTH, mixer, viewport};
use app_core::{Action, App, InsertSlotView, KeyChord, SendView, ViewSnapshot, scale_eighths};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

fn press(app: &mut App, keys: &[&str]) {
    for k in keys {
        app.dispatch_key(k.parse::<KeyChord>().unwrap());
    }
}

fn repeat(app: &mut App, key: &str, times: usize) {
    for _ in 0..times {
        press(app, &[key]);
    }
}

fn command(app: &mut App, text: &str) {
    press(app, &[":"]);
    for c in text.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(app, &["enter"]);
}

/// An app on the Mixer screen sized for `w` x `h`, with `tracks` tracks.
fn mixer_app(size: Size, tracks: usize) -> App {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, size.w, size.h)));
    for _ in 1..tracks {
        command(&mut app, "track");
    }
    press(&mut app, &["4"]);
    app
}

/// Adds a compressor to the cursor strip.
fn add_compressor(app: &mut App) {
    press(app, &["a", "j", "j", "enter"]);
}

/// The meter of the first strip, for a test to set.
fn meter(view: &mut ViewSnapshot) -> &mut app_core::MeterView {
    &mut view.mixer.as_mut().unwrap().strips[0].meter
}

#[test]
fn mixer_fits_100x30() {
    let v = viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)).mixer;
    assert_eq!((v.strips, v.meter_rows), (8, 12));
    let out = Probe::new(&mixer_app(T100, 1), T100).rows();
    assert!(
        out[5].contains("Track 1") && out[5].contains("Master"),
        "{out:?}"
    );
    assert!(
        out[27].contains("fader") && out[28].starts_with('\u{2514}'),
        "{out:?}"
    );
}

#[test]
fn mixer_fits_120x36() {
    let v = viewport(Rect::new(0, 0, 120, 36)).mixer;
    assert_eq!((v.strips, v.meter_rows), (10, 18));
    let out = Probe::new(&mixer_app(T120, 1), T120).rows();
    assert!(
        out[33].contains("fader") && out[34].starts_with('\u{2514}'),
        "{out:?}"
    );
}

#[test]
fn no_cell_written_outside_strip_columns() {
    let mut app = mixer_app(T120, 3);
    command(&mut app, "trackname AVeryLongTrackNameIndeed");
    add_compressor(&mut app);
    press(&mut app, &["S", "j", "enter"]);
    command(&mut app, "return");
    command(&mut app, "returnname AVeryLongReturnName");
    press(&mut app, &["h", "J", "J", "a", "enter"]);
    press(&mut app, &["K", "K"]);
    repeat(&mut app, "L", 30);
    repeat(&mut app, "j", 62);
    let probe = Probe::new(&app, T120);
    let l = probe.mixer().layout.clone();
    let strips = u16::try_from(probe.mixer().strips.len()).unwrap();
    let block_rows = l.rows.meter_top + l.rows.meter_rows;
    let owned = |x: u16| {
        let in_strip = x % l.strip_pitch < l.strip_width && x < l.master_x + l.strip_width;
        let beyond = x >= strips * l.strip_pitch && x < l.master_x;
        in_strip && !beyond
    };
    let gaps = (0..l.master_x + l.strip_pitch).filter(|x| !owned(*x));
    for x in gaps {
        let want = if l.divider_x.contains(&x) {
            "\u{2502}"
        } else {
            " "
        };
        for row in 0..block_rows {
            let cell = &probe.buffer[(l.origin.0 + x, BODY_Y + l.origin.1 + row)];
            assert_eq!(cell.symbol(), want, "x {x} row {row}");
        }
    }
    let all = probe.rows().join("\n");
    assert_shows(&all, &["R100", "-inf"]);
}

#[test]
fn strips_scroll_with_cursor_and_title_shows_range() {
    let mut app = mixer_app(T100, 12);
    let out = Probe::new(&app, T100).rows();
    assert!(
        out[4].contains("5-12 of 12") && out[4].contains('\u{2039}'),
        "{}",
        out[4]
    );
    repeat(&mut app, "h", 8);
    let out = Probe::new(&app, T100).rows();
    assert!(out[4].contains("4-11 of 12"), "{}", out[4]);
    assert!(
        out[4].contains('\u{2039}') && out[4].contains('\u{203a}'),
        "{}",
        out[4]
    );
}

#[test]
fn returns_and_master_pinned_with_dividers() {
    let mut app = mixer_app(T100, 3);
    command(&mut app, "return");
    command(&mut app, "return");
    let probe = Probe::new(&app, T100);
    let m = probe.mixer();
    assert_eq!(m.divider_before, Some(3));
    let x = |i: u16| m.layout.origin.0 + i * m.layout.strip_pitch - 1;
    for divider in [x(3), x(8)] {
        for row in 0..m.layout.rows.meter_top {
            let cell = &probe.buffer[(divider, BODY_Y + 1 + row)];
            assert_eq!(cell.symbol(), "\u{2502}", "x {divider} row {row}");
        }
    }
    assert_shows(
        &probe.rows().join("\n"),
        &["R1 Reverb", "R2 Reverb", "M Master"],
    );
    // Scrolled far right, the master and its divider stay.
    let mut app = mixer_app(T100, 12);
    command(&mut app, "return");
    let out = Probe::new(&app, T100);
    assert_shows(&out.rows().join("\n"), &["M Master"]);
}

#[test]
fn meter_glyph_per_level_and_partial_cell() {
    let mut view = mixer_app(T100, 1).view();
    meter(&mut view).fill_eighths = [28, 8];
    let probe = Probe::of(view, T100);
    let rows = u16::from(probe.mixer().strips[0].meter.rows);
    let top = probe.bars_top();
    let glyph = |col: u16, from_bottom: u16| {
        probe
            .cell(Some(0), col, top + rows - 1 - from_bottom)
            .symbol()
            .to_owned()
    };
    assert_eq!(
        [
            glyph(1, 0),
            glyph(1, 1),
            glyph(1, 2),
            glyph(1, 3),
            glyph(1, 4)
        ],
        ["\u{2588}", "\u{2588}", "\u{2588}", "\u{2584}", " "]
    );
    assert_eq!(glyph(2, 0), "\u{2588}");
    assert_eq!(glyph(2, 1), " ");
}

#[test]
fn meter_colour_thresholds() {
    for (db, want) in [
        (-13.0, Color::Green),
        (-11.0, Color::Yellow),
        (-4.0, Color::Yellow),
        (-2.0, Color::Red),
    ] {
        let mut view = mixer_app(T100, 1).view();
        let rows = meter(&mut view).rows;
        let e = scale_eighths(db, rows);
        meter(&mut view).fill_eighths = [e, e];
        let probe = Probe::of(view, T100);
        let top_cell = (e - 1) / 8;
        let row = probe.bars_top() + u16::from(rows) - 1 - top_cell;
        assert_eq!(probe.cell(Some(0), 1, row).fg, want, "{db} dB");
    }
}

#[test]
fn hold_mark_and_clip_cell() {
    let mut view = mixer_app(T100, 1).view();
    let m = meter(&mut view);
    m.fill_eighths = [8, 8];
    m.hold_eighth = [40, 0];
    m.clipped = true;
    let probe = Probe::of(view, T100);
    let rows = u16::from(probe.mixer().strips[0].meter.rows);
    let hold_row = probe.bars_top() + rows - 1 - 4;
    let hold = probe.cell(Some(0), 1, hold_row);
    assert_eq!((hold.symbol(), hold.fg), ("\u{2594}", Color::Green));
    assert_eq!(
        probe.cell(Some(0), 2, hold_row).symbol(),
        " ",
        "no hold on the right"
    );
    let clip = probe.cell(Some(0), 1, probe.bars_top() - 1);
    assert_eq!(clip.symbol(), "!");
    assert_eq!(clip.fg, Color::Red);
    assert!(clip.modifier.contains(Modifier::BOLD));
}

#[test]
fn gr_column_reversed_lower_eighth() {
    let mut view = mixer_app(T100, 1).view();
    meter(&mut view).gr_eighths = 12;
    let probe = Probe::of(view, T100);
    let top = probe.bars_top();
    let full = probe.cell(Some(0), 6, top);
    assert_eq!((full.symbol(), full.fg), ("\u{2588}", Color::Red));
    let part = probe.cell(Some(0), 6, top + 1);
    assert_eq!((part.symbol(), part.fg), ("\u{2584}", Color::Red));
    assert!(part.modifier.contains(Modifier::REVERSED));
    assert_eq!(probe.cell(Some(0), 6, top + 2).symbol(), " ");
}

/// The row of the first cell showing `symbol` in column `col` of the strip.
fn row_of(probe: &Probe, col: u16, symbol: &str) -> Option<u16> {
    let l = &probe.mixer().layout;
    (probe.bars_top()..l.rows.meter_top + l.rows.meter_rows)
        .find(|row| probe.cell(Some(0), col, *row).symbol() == symbol)
}

#[test]
fn fader_cap_and_zero_tick_positions() {
    for size in [T100, T120] {
        let Size { w, h } = size;
        let app = mixer_app(size, 1);
        let mut at_zero = Probe::new(&app, size);
        let cap = row_of(&at_zero, 4, "\u{25c6}").unwrap();
        // A meter at 0 dB tops out on the same row as the cap, also where 0 dB
        // falls on a cell boundary (11 bar rows).
        let mut view = at_zero.view.clone();
        let rows = meter(&mut view).rows;
        let e = scale_eighths(0.0, rows);
        meter(&mut view).fill_eighths = [e, e];
        at_zero = Probe::of(view, size);
        let top = (e - 1) / 8;
        assert_eq!(
            at_zero.bars_top() + u16::from(rows) - 1 - top,
            cap,
            "{w}x{h}"
        );
        // With the fader lowered the tick stays on that row.
        let mut lowered = mixer_app(size, 1);
        repeat(&mut lowered, "j", 10);
        let probe = Probe::new(&lowered, size);
        assert_eq!(row_of(&probe, 4, "\u{2508}"), Some(cap), "{w}x{h}");
        assert!(row_of(&probe, 4, "\u{25c6}").unwrap() > cap);
    }
}

#[test]
fn fader_over_uses_over_colour() {
    let mut app = mixer_app(T100, 1);
    repeat(&mut app, "k", 2);
    let probe = Probe::new(&app, T100);
    let text = probe.cell(Some(0), 0, 3);
    assert_eq!((text.symbol(), text.fg), ("2", Color::LightRed));
    let cap_row = row_of(&probe, 4, "\u{25c6}").unwrap();
    let cap = probe.cell(Some(0), 4, cap_row);
    assert_eq!(cap.fg, Color::LightRed);
    assert!(cap.modifier.contains(Modifier::BOLD));
    let normal = Probe::new(&mixer_app(T100, 1), T100);
    assert_ne!(normal.cell(Some(0), 0, 3).fg, Color::LightRed);
}

#[test]
fn key_listen_marker_on_insert_slot() {
    let mut app = mixer_app(T100, 2);
    add_compressor(&mut app);
    press(&mut app, &["S", "j", "enter"]);
    let mut view = app.view();
    let slot = |view: &ViewSnapshot| view.mixer.as_ref().unwrap().strips[1].inserts[0].clone();
    let row = |view: &ViewSnapshot| {
        let probe = Probe::of(view.clone(), T100);
        let r = probe.mixer().layout.rows.insert_first;
        (0..9)
            .map(|c| probe.cell(Some(1), c, r).symbol().to_owned())
            .collect::<String>()
    };
    assert_eq!(slot(&view).key.as_deref(), Some("Track 1"));
    assert_eq!(row(&view), "[CP]<Trac");
    view.mixer.as_mut().unwrap().strips[1].inserts[0].listen = true;
    assert_eq!(row(&view), "[CP]>Trac");
}

#[test]
fn pan_slider_positions() {
    let mut view = mixer_app(T100, 1).view();
    for (pan, want) in [
        (-1.0, "\u{25cf}\u{b7}\u{b7}\u{b7}\u{25ba}"),
        (0.0, "\u{25c4}\u{b7}\u{25cf}\u{b7}\u{25ba}"),
        (1.0, "\u{25c4}\u{b7}\u{b7}\u{b7}\u{25cf}"),
    ] {
        view.mixer.as_mut().unwrap().strips[0].pan = pan;
        let probe = Probe::of(view.clone(), T100);
        let got: String = (2..=6)
            .map(|c| probe.cell(Some(0), c, 2).symbol().to_owned())
            .collect();
        assert_eq!(got, want, "pan {pan}");
    }
}

#[test]
fn insert_and_send_rows_and_overflow_marker() {
    let mut view = mixer_app(T100, 1).view();
    let m = view.mixer.as_mut().unwrap();
    let slot = InsertSlotView {
        kind_label: "DL",
        bypassed: true,
        selected: false,
        key: None,
        listen: false,
    };
    m.strips[0].inserts = vec![slot; 4];
    m.strips[0].insert_more = 3;
    m.strips[0].sends = vec![SendView {
        name: "Rev".into(),
        level_text: " -12".into(),
        fill: 0.5,
        pre: true,
        selected: false,
    }];
    m.strips[0].send_more = 2;
    let probe = Probe::of(view, T100);
    let l = probe.mixer().layout.clone();
    let text = |row: u16| -> String {
        (0..9)
            .map(|c| probe.cell(Some(0), c, row).symbol().to_owned())
            .collect()
    };
    assert_eq!(text(l.rows.insert_first), "[DL]     ");
    assert_eq!(text(l.rows.send_first - 1), "[DL]   +3");
    assert!(
        text(l.rows.send_first).starts_with("Rev -12"),
        "{}",
        text(l.rows.send_first)
    );
    let send = probe.cell(Some(0), 0, l.rows.send_first);
    assert!(
        send.modifier.contains(Modifier::UNDERLINED),
        "pre-fader send"
    );
    assert!(text(l.rows.meter_top - 1).ends_with("+2"));
    assert_eq!(
        probe.cell(Some(0), 0, l.rows.insert_first).fg,
        Color::DarkGray
    );
}

#[test]
fn only_the_selected_strip_name_is_a_filled_block() {
    let mut app = mixer_app(T100, 2);
    press(&mut app, &["h"]);
    let probe = Probe::new(&app, T100);
    let selected = probe.cell(Some(0), 0, 0);
    assert_eq!(selected.fg, Color::Black);
    assert_ne!(selected.bg, Color::Reset);
    for other in [Some(1), None] {
        let cell = probe.cell(other, 0, 0);
        assert_eq!(cell.bg, Color::Reset, "{other:?}");
        assert_ne!(cell.fg, Color::Reset, "{other:?}");
    }
}

/// The rows of the first strip's first column that are drawn reversed.
fn reversed_rows(app: &App) -> Vec<u16> {
    let probe = Probe::new(app, T100);
    let rows = &probe.mixer().layout.rows;
    (0..rows.meter_top)
        .filter(|r| {
            let cell = probe.cell(Some(0), 0, *r);
            cell.modifier.contains(Modifier::REVERSED)
        })
        .collect()
}

#[test]
fn the_focused_area_is_always_marked_even_when_empty() {
    let mut app = mixer_app(T100, 1);
    let rows = Probe::new(&app, T100).mixer().layout.rows;
    let shows = |app: &App, text: &str| Probe::new(app, T100).rows().join("\n").contains(text);
    assert_eq!(reversed_rows(&app), [rows.db]);
    press(&mut app, &["J"]);
    assert_eq!(reversed_rows(&app), [rows.insert_first]);
    assert!(shows(&app, "+ insert") && !shows(&app, "+ send"));
    press(&mut app, &["J"]);
    assert_eq!(reversed_rows(&app), [rows.send_first]);
    assert!(shows(&app, "+ send") && !shows(&app, "+ insert"));
    command(&mut app, "return");
    press(&mut app, &["h", "J", "J", "a", "enter"]);
    assert_eq!(reversed_rows(&app), [rows.send_first]);
    assert!(!shows(&app, "+ send"), "a real send replaces the marker");
    assert!(shows(&app, "H/L:send level"));
    assert!(!shows(&app, "j/k:pick"), "there is only one send");
    press(&mut app, &["?"]);
    assert!(shows(&app, "Send +/pan right"), "the help says so too");
}

#[test]
fn the_footer_shows_the_keys_of_the_focused_area() {
    let mut app = mixer_app(T100, 1);
    let footer = |app: &App| Probe::new(app, T100).rows()[29].clone();
    assert_shows(
        &footer(&app),
        &["LEVEL", "j/k:fader", "J:to inserts", "q:quit"],
    );
    press(&mut app, &["J"]);
    assert_shows(&footer(&app), &["INSERTS", "a:add insert", "J:to sends"]);
    add_compressor(&mut app);
    assert_shows(
        &footer(&app),
        &["INSERTS", "j/k:pick", "x:remove", "e:edit", "q:quit"],
    );
    press(&mut app, &["e"]);
    assert_shows(&footer(&app), &["EDITOR", "h/l:change", "e:close"]);
    press(&mut app, &["esc", "J"]);
    assert_shows(&footer(&app), &["SENDS", "R:new return", "J:to level"]);
}

#[test]
fn key_only_strip_greys_solo() {
    let mut app = mixer_app(T100, 1);
    let normal = Probe::new(&app, T100);
    assert_ne!(normal.cell(Some(0), 3, 1).fg, Color::DarkGray);
    assert_eq!(normal.cell(Some(0), 5, 1).symbol(), " ");
    press(&mut app, &["o"]);
    let probe = Probe::new(&app, T100);
    assert_eq!(probe.cell(Some(0), 3, 1).fg, Color::DarkGray);
    assert_eq!(probe.cell(Some(0), 5, 1).symbol(), "K");
}

#[test]
fn editor_panel_lists_param_rows() {
    let mut app = mixer_app(T100, 6);
    add_compressor(&mut app);
    press(&mut app, &["e"]);
    let probe = Probe::new(&app, T100);
    let m = probe.mixer();
    assert!(m.strips.len() < 8, "the panel takes strip columns");
    let all = probe.rows().join("\n");
    assert_shows(
        &all,
        &["Compressor 1/1 on Track 6", "Threshold", "Ratio", "Attack"],
    );
    let editor = m.editor.as_ref().unwrap();
    assert!(editor.rows.len() >= 4);
    // The first row is selected and drawn reversed.
    let x = m.layout.origin.0 + m.layout.editor_x.unwrap() + 1;
    assert!(
        probe.buffer[(x, BODY_Y + 2)]
            .modifier
            .contains(Modifier::REVERSED)
    );
}

#[test]
fn editor_panel_leaves_the_detail_line_whole() {
    let mut app = mixer_app(T100, 2);
    add_compressor(&mut app);
    press(&mut app, &["e"]);
    let probe = Probe::new(&app, T100);
    let m = probe.mixer();
    let detail = m.detail.clone();
    assert!(detail.contains("rms"), "{detail}");
    let row = m.layout.origin.1 + m.layout.rows.meter_top + m.layout.rows.meter_rows;
    let drawn = probe.rows()[usize::from(BODY_Y + row)].clone();
    let detail: String = detail.chars().take(usize::from(T100.w) - 4).collect();
    assert!(drawn.contains(&detail), "{drawn:?} lacks {detail:?}");
}

#[test]
fn mixer_uses_only_named_colours() {
    let mut app = mixer_app(T120, 3);
    add_compressor(&mut app);
    repeat(&mut app, "k", 3);
    press(&mut app, &["S", "j", "enter", "e"]);
    let mut view = app.view();
    let m = meter(&mut view);
    m.fill_eighths = [60, 90];
    m.hold_eighth = [80, 95];
    m.clipped = true;
    m.gr_eighths = 20;
    let probe = Probe::of(view, T120);
    assert_named_colours(&probe.buffer);
    let mut found = false;
    for cell in &probe.buffer.content {
        found |= cell.fg == Color::LightRed && cell.modifier.contains(Modifier::BOLD);
    }
    assert!(found, "the over colour is in use");
}

#[test]
fn tiny_window_does_not_panic() {
    let app = mixer_app(T100, 3);
    let view = app.view();
    for (w, h) in [(1, 1), (0, 0), (5, 3), (30, 8), (99, 29)] {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| mixer::draw(f, f.area(), &view)).unwrap();
        render_view(&view, w, h);
    }
}

/// The lines of the help overlay at the minimum size, against its capacity.
fn help_overflow(app: &mut App) -> (usize, usize) {
    app.dispatch(Action::HelpToggle);
    let view = app.view();
    let groups = view.help.as_ref().unwrap();
    let lines = help_lines(groups, usize::from(MIN_WIDTH - 10) / 3);
    let height = usize::from(MIN_HEIGHT) - 4 - 2;
    (lines.len(), 3 * height)
}

#[test]
fn help_overlay_fits_with_mixer_group_at_100x30() {
    let mut app = mixer_app(T100, 1);
    let (lines, capacity) = help_overflow(&mut app);
    assert!(lines <= capacity, "{lines} lines, room for {capacity}");
}

#[test]
fn help_overlay_fits_with_editor_group_open_at_100x30() {
    let mut app = mixer_app(T100, 1);
    add_compressor(&mut app);
    press(&mut app, &["e"]);
    let (lines, capacity) = help_overflow(&mut app);
    assert!(lines <= capacity, "{lines} lines, room for {capacity}");
    let out = render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    assert_shows(&out, &["mixer_editor", "Close the insert"]);
}
