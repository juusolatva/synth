//! Snapshot tests: render a view into a `TestBackend` and assert on the rows
//! of text (colours only where text cannot tell, such as the playhead).

use super::*;
use app_core::{Action, App, AudioView};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

pub(super) fn render_buffer(view: &ViewSnapshot, w: u16, h: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| draw(f, view)).unwrap();
    terminal.backend().buffer().clone()
}

pub(super) fn rows(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

pub(super) fn render_view(view: &ViewSnapshot, w: u16, h: u16) -> String {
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

pub(super) fn running_view(peak_db: f32, fader_db: f32) -> ViewSnapshot {
    let mut v = App::new().view();
    v.audio = AudioView::Running {
        device: "Test Device".into(),
        fader_db,
        peak_db,
        peak_hold_db: peak_db,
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

/// Asserts that no cell uses an indexed or RGB colour (theme-dependent).
#[track_caller]
pub(super) fn assert_named_colours(buffer: &Buffer) {
    for (i, cell) in buffer.content.iter().enumerate() {
        for c in [cell.fg, cell.bg, cell.underline_color] {
            assert!(
                !matches!(c, Color::Indexed(_) | Color::Rgb(..)),
                "theme-dependent colour {c:?} in cell {i} {:?}",
                cell.symbol()
            );
        }
    }
}

/// Asserts that every needle appears in the rendered text.
#[track_caller]
pub(super) fn assert_shows(out: &str, needles: &[&str]) {
    let missing: Vec<&&str> = needles.iter().filter(|n| !out.contains(**n)).collect();
    assert!(missing.is_empty(), "missing {missing:?} in:\n{out}");
}

fn step_x(step: u16) -> u16 {
    1 + 5 + step * 2 + step / 4 + 1
}

#[test]
fn transport_bar_shows_position_tempo_loop_and_patch() {
    let out = render_view(&App::new().view(), 120, 36);
    assert_shows(
        &out,
        &[
            "synth  Untitled",
            "001.01.000",
            "00:00.0",
            "120.0 BPM 4/4",
            "LOOP[1.1-5.1]",
            "patch: Init",
            "audio off",
        ],
    );
}

#[test]
fn transport_bar_with_loop_off_and_playing() {
    let mut v = App::new().view();
    v.transport.loop_region = None;
    v.transport.playing = true;
    v.transport.playhead_tick = 3840 + 960 + 5;
    v.transport.position_ms = 65_432;
    let out = render_view(&v, 120, 36);
    assert_shows(&out, &["LOOP off", "002.02.005", "01:05.4", "\u{25b6}"]);
}

#[test]
fn tabs_and_status_line() {
    let out = render_view(&App::new().view(), 120, 36);
    assert_shows(
        &out,
        &[
            "1 Arr",
            "2 Pat",
            "4 Mix",
            "NORMAL  Pat  C4 step 1/64 vel -",
            "q:quit",
        ],
    );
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
    // A note, the cursor on a note (brackets), and an empty step.
    assert_eq!(
        [cell(0), cell(4), cell(1)],
        ["\u{2588}\u{2588}", "[]", "\u{b7} "],
        "steps 1, 5 and 2 in: {c4}"
    );
    // Bar separator before step 0 and beat separators before steps 4 and 12.
    let before = |step: u16| cells[usize::from(step_x(step)) - 1];
    assert_eq!(
        [before(0), before(4), before(12)],
        ['\u{2503}', '\u{2502}', '\u{2502}'],
        "separators in: {c4}"
    );
    // Header, ruler with bar and beat numbers, and the piano column.
    let out = rows.join("\n");
    assert_shows(
        &out,
        &[
            "Pattern 1  64 steps, 15360 ticks",
            "C#4",
            "B4 ",
            "C3 ",
            "C4 step 5/64 vel 100",
        ],
    );
    assert!(rows.iter().any(|r| r.contains("1  2") || r.contains("1 ")));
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
        (Action::ScreenMixer, "arrives in M12"),
    ] {
        let mut app = App::new();
        app.dispatch(action);
        let out = render_view(&app.view(), 120, 36);
        assert!(out.contains(text), "{out}");
    }
}

#[test]
fn mixer_placeholder_label_is_m12() {
    let mut app = App::new();
    app.dispatch(Action::ScreenMixer);
    let out = render_view(&app.view(), 120, 36);
    assert!(
        out.contains("arrives in M12") && !out.contains("M8"),
        "{out}"
    );
}

#[test]
fn the_pattern_screen_and_transport_use_only_named_colours() {
    let mut app = app_with_steps();
    app.dispatch(Action::StepToggle);
    assert_named_colours(&render_buffer(&app.view(), 120, 36));
    assert_named_colours(&render_buffer(&running_view(-3.0, 0.0), 120, 36));
}

#[test]
fn picker_overlay_lists_the_presets() {
    let mut app = App::new();
    app.dispatch(Action::PickerOpen);
    app.dispatch(Action::PickerDown);
    let out = render_view(&app.view(), 120, 36);
    assert_shows(
        &out,
        &[
            "Patch",
            "  Init",
            "> Sub Pluck Bass",
            "Saw Lead",
            "Warm Pad",
        ],
    );
}

#[test]
fn help_overlay_groups_the_bindings() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let out = render_view(&app.view(), 120, 36);
    assert_shows(
        &out,
        &["Help", "global", "pattern", "space", "Toggle the step"],
    );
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
    assert_shows(
        &out,
        &[
            "fader   -3.0 dB",
            "-12.0 dBFS",
            "xruns 2",
            "CPU   5%",
            "Output: Test Device",
        ],
    );
}

#[test]
fn a_stream_error_is_visible_at_the_minimum_width_with_a_long_device_name() {
    let mut v = running_view(-20.0, 0.0);
    v.audio = AudioView::Running {
        device: "pipewire:alsa_output.pci-0000_00_1f.3.analog-stereo".into(),
        fader_db: 0.0,
        peak_db: -20.0,
        peak_hold_db: -20.0,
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
fn the_recovery_banner_fits_the_minimum_width_and_keeps_the_clock() {
    let mut v = running_view(-20.0, 0.0);
    v.audio = AudioView::Recovering {
        reason: "DeviceNotAvailable".into(),
        failures: 11,
        retry_in_ms: 4_200,
        last_error: Some("open device: no device with id alsa:pipewire-very-long".into()),
    };
    let buffer = render_buffer(&v, MIN_WIDTH, MIN_HEIGHT);
    let all = rows(&buffer);
    assert!(
        all[2].contains("AUDIO LOST: DeviceNotAvailable, retry in 5s (attempt 12)"),
        "{}",
        all[2]
    );
    assert!(all[2].contains("open device"), "{}", all[2]);
    assert!(all[1].contains("BPM"), "{}", all[1]);
    assert_eq!(buffer[(1, 2)].fg, Color::Red);
    assert_eq!(all[2].chars().count(), usize::from(MIN_WIDTH));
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

/// The audio row of a render of `view`.
fn audio_row(view: &ViewSnapshot) -> String {
    rows(&render_buffer(view, MIN_WIDTH, MIN_HEIGHT))[2].clone()
}

#[test]
fn meter_render_differs_between_levels() {
    let quiet = render_buffer(&running_view(-50.0, 0.0), MIN_WIDTH, MIN_HEIGHT);
    let loud = render_buffer(&running_view(-10.0, 0.0), MIN_WIDTH, MIN_HEIGHT);
    assert_ne!(quiet, loud);
}

#[test]
fn hold_tick_drawn() {
    let mut v = running_view(-30.0, 0.0);
    assert!(
        !audio_row(&v).contains('|'),
        "no tick when the hold is the bar"
    );
    let AudioView::Running { peak_hold_db, .. } = &mut v.audio else {
        panic!()
    };
    *peak_hold_db = -6.0;
    let held = audio_row(&v);
    assert!(held.contains('|'), "{held}");
    let buffer = render_buffer(&v, MIN_WIDTH, MIN_HEIGHT);
    let col = u16::try_from(held.chars().position(|c| c == '|').unwrap()).unwrap();
    assert_eq!(buffer[(col, 2)].fg, Color::Yellow);
}
