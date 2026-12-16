//! Snapshot tests: render a view into a `TestBackend` and assert on the rows
//! of text (colours only where text cannot tell, such as the playhead).

use super::*;
use app_core::{Action, App, AudioView};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

fn render_buffer(view: &ViewSnapshot, w: u16, h: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| draw(f, view)).unwrap();
    terminal.backend().buffer().clone()
}

fn rows(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn render_view(view: &ViewSnapshot, w: u16, h: u16) -> String {
    rows(&render_buffer(view, w, h)).join("\n")
}

/// An app on the Pattern screen with steps 1 and 5 on at C4, cursor on step 5.
fn app_with_steps() -> App {
    let mut app = App::new();
    app.set_grid_rows(grid_rows(Rect::new(0, 0, 120, 36)));
    app.dispatch(Action::StepToggle);
    for _ in 0..4 {
        app.dispatch(Action::CursorRight);
    }
    app.dispatch(Action::StepToggle);
    app
}

fn running_view(peak_db: f32, fader_db: f32) -> ViewSnapshot {
    let mut v = App::new().view();
    v.audio = AudioView::Running {
        device: "Test Device".into(),
        fader_db,
        peak_db,
        cpu: 0.05,
        xruns: 2,
        stream_error: None,
    };
    v
}

/// The text row of the grid for C4 and the x of a step's first cell.
fn c4_row(rows: &[String]) -> usize {
    rows.iter().position(|r| r.contains("C4 ")).expect("C4 row")
}

fn step_x(step: u16) -> u16 {
    1 + 5 + step * 2 + step / 4 + 1
}

#[test]
fn transport_bar_shows_position_tempo_loop_and_patch() {
    let out = render_view(&App::new().view(), 120, 36);
    assert!(out.contains("synth  Untitled"), "{out}");
    assert!(out.contains("001.01.000"), "{out}");
    assert!(out.contains("00:00.0"), "{out}");
    assert!(out.contains("120.0 BPM 4/4"), "{out}");
    assert!(out.contains("LOOP[1.1-5.1]"), "{out}");
    assert!(out.contains("patch: Init"), "{out}");
    assert!(out.contains("audio off"), "{out}");
}

#[test]
fn transport_bar_with_loop_off_and_playing() {
    let mut v = App::new().view();
    v.transport.loop_region = None;
    v.transport.playing = true;
    v.transport.playhead_tick = 3840 + 960 + 5;
    v.transport.position_ms = 65_432;
    let out = render_view(&v, 120, 36);
    assert!(out.contains("LOOP off"), "{out}");
    assert!(out.contains("002.02.005"), "{out}");
    assert!(out.contains("01:05.4"), "{out}");
    assert!(out.contains('\u{25b6}'), "{out}");
}

#[test]
fn tabs_and_status_line() {
    let out = render_view(&App::new().view(), 120, 36);
    assert!(out.contains("1 Arr"), "{out}");
    assert!(out.contains("2 Pat"), "{out}");
    assert!(out.contains("4 Mix"), "{out}");
    assert!(out.contains("NORMAL  Pat  C4 step 1/64 vel -"), "{out}");
    assert!(out.contains("q:quit"), "{out}");
}

#[test]
fn grid_shows_notes_cursor_and_separators() {
    let view = app_with_steps().view();
    let rows = rows(&render_buffer(&view, 120, 36));
    let c4 = &rows[c4_row(&rows)];
    let cells: Vec<char> = c4.chars().collect();
    let cell = |step: u16| -> String {
        let x = usize::from(step_x(step));
        cells[x..x + 2].iter().collect()
    };
    assert_eq!(cell(0), "\u{2588}\u{2588}", "note on step 1: {c4}");
    assert_eq!(cell(4), "[]", "the cursor on a note shows brackets: {c4}");
    assert_eq!(cell(1), "\u{b7} ", "empty step: {c4}");
    // Bar separator before step 0 and beat separators before steps 4, 8, 12.
    assert_eq!(cells[usize::from(step_x(0)) - 1], '\u{2503}');
    assert_eq!(cells[usize::from(step_x(4)) - 1], '\u{2502}');
    assert_eq!(cells[usize::from(step_x(12)) - 1], '\u{2502}');
    // Header, ruler with bar and beat numbers, and the piano column.
    let out = rows.join("\n");
    assert!(out.contains("Pattern 1  64 steps, 15360 ticks"), "{out}");
    assert!(out.contains("C#4"), "{out}");
    assert!(out.contains("B4 ") && out.contains("C3 "), "{out}");
    assert!(rows.iter().any(|r| r.contains("1  2") || r.contains("1 ")));
    assert!(out.contains("C4 step 5/64 vel 100"), "{out}");
}

#[test]
fn cursor_on_an_empty_cell_is_visible_in_text() {
    let mut app = App::new();
    app.set_grid_rows(grid_rows(Rect::new(0, 0, 120, 36)));
    let rows = rows(&render_buffer(&app.view(), 120, 36));
    let c4 = &rows[c4_row(&rows)];
    let x = usize::from(step_x(0));
    let cells: Vec<char> = c4.chars().collect();
    assert_eq!(cells[x..x + 2].iter().collect::<String>(), "[]", "{c4}");
}

#[test]
fn playhead_column_is_highlighted() {
    let mut v = app_with_steps().view();
    v.transport.playing = true;
    v.grid.playhead = Some(2 * 240 + 10);
    let buffer = render_buffer(&v, 120, 36);
    let y = u16::try_from(c4_row(&rows(&buffer))).unwrap();
    let bg = |step: u16| buffer[(step_x(step), y - 1)].bg;
    assert_ne!(
        bg(2),
        bg(1),
        "the playhead step differs from its neighbours"
    );
    assert_eq!(bg(1), bg(3));
}

#[test]
fn the_grid_scrolls_to_the_cursor() {
    let mut app = App::new();
    app.set_grid_rows(grid_rows(Rect::new(0, 0, 120, 36)));
    for _ in 0..4 {
        app.dispatch(Action::CursorOctaveUp);
    }
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("C8 "), "cursor at C8 is visible\n{out}");
    assert!(!out.contains("C3 "), "C3 scrolled away\n{out}");
}

#[test]
fn long_patterns_page_by_bar() {
    let mut app = App::new();
    app.set_grid_rows(grid_rows(Rect::new(0, 0, 120, 36)));
    // The default pattern has four bars; 120 columns hold three, so moving
    // into bar 4 flips to the second page, whose first bar is bar 4.
    let ruler_start = |app: &App| {
        let rows = rows(&render_buffer(&app.view(), 120, 36));
        let ruler = rows
            .iter()
            .find(|r| r.starts_with("\u{2502}      "))
            .cloned();
        ruler
            .expect("ruler row")
            .chars()
            .skip(6)
            .collect::<String>()
    };
    for _ in 0..40 {
        app.dispatch(Action::CursorRight);
    }
    assert!(render_view(&app.view(), 120, 36).contains("step 41/64"));
    assert!(ruler_start(&app).trim_start().starts_with("1 "), "page 1");
    for _ in 0..10 {
        app.dispatch(Action::CursorRight);
    }
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("step 51/64"), "{out}");
    assert!(
        ruler_start(&app).trim_start().starts_with("4 "),
        "page 2 starts at bar 4\n{out}"
    );
    for _ in 0..40 {
        app.dispatch(Action::CursorRight);
    }
    assert!(
        render_view(&app.view(), 120, 36).contains("step 64/64"),
        "clamped to the end"
    );
}

#[test]
fn placeholders_name_their_milestone() {
    for (action, text) in [
        (Action::ScreenArrangement, "arrives in M11"),
        (Action::ScreenInstrument, "arrives in M10"),
        (Action::ScreenMixer, "arrives in M8"),
    ] {
        let mut app = App::new();
        app.dispatch(action);
        let out = render_view(&app.view(), 120, 36);
        assert!(out.contains(text), "{out}");
    }
}

#[test]
fn picker_overlay_lists_the_presets() {
    let mut app = App::new();
    app.dispatch(Action::PickerOpen);
    app.dispatch(Action::PickerDown);
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("Patch"), "{out}");
    assert!(out.contains("  Init"), "{out}");
    assert!(out.contains("> Sub Pluck Bass"), "{out}");
    assert!(
        out.contains("Saw Lead") && out.contains("Warm Pad"),
        "{out}"
    );
}

#[test]
fn help_overlay_groups_the_bindings() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("Help"), "{out}");
    assert!(out.contains("global"), "{out}");
    assert!(out.contains("pattern"), "{out}");
    assert!(out.contains("space"), "{out}");
    assert!(out.contains("Toggle the step"), "{out}");
}

#[test]
fn command_line_replaces_the_status_line() {
    let mut app = App::new();
    app.dispatch(Action::CommandOpen);
    for c in "bpm 90".chars() {
        app.dispatch_key(app_core::KeyChord::char(c));
    }
    let out = render_view(&app.view(), 120, 36);
    let last = out.lines().last().unwrap();
    assert!(last.starts_with(":bpm 90"), "{last}");
    assert!(!out.contains("q:quit"), "{out}");
}

#[test]
fn status_message_is_shown() {
    let mut app = App::new();
    app.dispatch(Action::TransportPlayStop);
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("Audio is not running"), "{out}");
}

#[test]
fn dirty_title_has_a_star() {
    let out = render_view(&app_with_steps().view(), 120, 36);
    assert!(out.contains("Untitled*"), "{out}");
}

#[test]
fn renders_running_audio() {
    let out = render_view(&running_view(-12.0, -3.0), 120, 36);
    assert!(out.contains("fader   -3.0 dB"), "{out}");
    assert!(out.contains("-12.0 dBFS"), "{out}");
    assert!(out.contains("xruns 2"), "{out}");
    assert!(out.contains("CPU   5%"), "{out}");
    assert!(out.contains("Output: Test Device"), "{out}");
}

#[test]
fn a_stream_error_is_visible_at_the_minimum_width_with_a_long_device_name() {
    let mut v = running_view(-20.0, 0.0);
    v.audio = AudioView::Running {
        device: "pipewire:alsa_output.pci-0000_00_1f.3.analog-stereo".into(),
        fader_db: 0.0,
        peak_db: -20.0,
        cpu: 0.5,
        xruns: 123,
        stream_error: Some(app_core::StreamErrorCode::DeviceNotAvailable),
    };
    let buffer = render_buffer(&v, MIN_WIDTH, MIN_HEIGHT);
    let audio_row = rows(&buffer)[2].clone();
    assert!(audio_row.contains("ERR DeviceNotAvailable"), "{audio_row}");
    let col = audio_row.find("ERR").unwrap(); // ASCII before it
    assert_eq!(buffer[(u16::try_from(col).unwrap(), 2)].fg, Color::Red);
}

#[test]
fn silent_meter_and_bottom_fader_show_minus_inf() {
    let out = render_view(&running_view(-60.0, app_core::FADER_MIN_DB), 120, 36);
    assert!(out.contains("fader   -inf dB"), "{out}");
    assert!(out.contains("-inf dBFS"), "{out}");
}

#[test]
fn audio_error_is_shown() {
    let app = App::with_audio_error(
        app_core::default_song(),
        None,
        "build stream: device busy".into(),
    );
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("NO AUDIO"), "{out}");
    assert!(out.contains("device busy"), "{out}");
}

#[test]
fn too_small_terminal_shows_a_message() {
    let out = render_view(&App::new().view(), 99, 30);
    assert!(
        out.contains("Terminal too small: 99x30, need 100x30"),
        "{out}"
    );
    let out = render_view(&App::new().view(), 120, 29);
    assert!(out.contains("Terminal too small"), "{out}");
    let out = render_view(&App::new().view(), 100, 30);
    assert!(!out.contains("too small"), "{out}");
    assert!(out.contains("q:quit"), "{out}");
}

#[test]
fn tiny_terminal_does_not_panic() {
    render_view(&running_view(-1.0, 6.0), 1, 1);
    render_view(&running_view(-1.0, 6.0), 0, 0);
    render_view(
        &App::with_audio_error(app_core::default_song(), None, "x".repeat(500)).view(),
        3,
        2,
    );
}

#[test]
fn every_screen_and_overlay_fits_the_minimum_size() {
    for screen in [
        Action::ScreenArrangement,
        Action::ScreenPattern,
        Action::ScreenInstrument,
        Action::ScreenMixer,
    ] {
        for overlay in [None, Some(Action::PickerOpen), Some(Action::HelpToggle)] {
            let mut app = app_with_steps();
            app.dispatch(screen);
            if let Some(o) = overlay {
                app.dispatch(o);
            }
            render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
        }
    }
}

#[test]
fn grid_rows_follow_the_terminal_height() {
    assert_eq!(grid_rows(Rect::new(0, 0, 120, 36)), 36 - 3 - 1 - 1 - 3);
    assert_eq!(grid_rows(Rect::new(0, 0, 100, 30)), 30 - 3 - 1 - 1 - 3);
    assert_eq!(grid_rows(Rect::new(0, 0, 10, 2)), 1);
}
