//! Snapshot tests: render a view into a `TestBackend` and assert on the rows
//! of text (colours only where text cannot tell, such as the playhead).

use super::*;
use app_core::{Action, App, AudioView, Button, Modifiers, Pointer, PointerKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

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
pub(super) fn app_with_steps() -> App {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    app.dispatch(Action::NoteToggle);
    for _ in 0..4 {
        app.dispatch(Action::CursorRight);
    }
    app.dispatch(Action::NoteToggle);
    app
}

pub(super) fn running_view(peak_db: f32, fader_db: f32) -> ViewSnapshot {
    let mut v = App::new().view();
    v.audio = AudioView::Running {
        device: "Test Device".into(),
        fader_db,
        peak_db,
        peak_hold_db: peak_db,
        master_peak_l_db: peak_db,
        master_peak_r_db: peak_db,
        cpu: 0.05,
        xruns: 2,
        stream_error: None,
    };
    v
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
fn transport_bar_shows_a_take_its_count_in_and_the_click() {
    let mut v = App::new().view();
    v.transport.playing = true;
    v.transport.recording = true;
    v.transport.count_in = Some(3);
    v.transport.click = true;
    let out = render_view(&v, 100, 30);
    assert_shows(
        &out,
        &["\u{25cf}REC COUNT 3  001.01.000", "CLICK", "patch: Init"],
    );
    assert!(
        !out.contains('\u{25b6}'),
        "in place of the play glyph:\n{out}"
    );
    v.transport.recording = false;
    v.transport.count_in = None;
    v.transport.click = false;
    let out = render_view(&v, 100, 30);
    assert!(!out.contains("REC") && !out.contains("COUNT") && !out.contains("CLICK"));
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
            "Wide Lead",
            "Hollow Lead",
            "Wobble Bass",
            "Growl Bass",
            "Drift Pad",
            "Breath Pad",
            "Kick",
            "Snare",
            "Closed Hi-hat",
            "Open Hi-hat",
            "Crash",
        ],
    );
}

#[test]
fn long_picker_keeps_the_selected_row_visible() {
    let items: Vec<String> = (0..40).map(|i| format!("Source {i}")).collect();
    for selected in [0, 27, 28, 39] {
        let mut view = App::new().view();
        view.picker = Some(app_core::PickerView {
            title: "Key",
            items: items.clone(),
            details: vec![String::new(); items.len()],
            selected,
        });
        let out = render_view(&view, 100, 30);
        assert!(
            out.contains(&format!("> Source {selected}")),
            "selected {selected} must be drawn"
        );
    }
}

#[test]
fn a_click_on_a_drawn_picker_item_chooses_it() {
    for (w, h) in [(100, 30), (121, 37), (190, 40)] {
        let mut app = App::new();
        app.set_viewport(viewport(Rect::new(0, 0, w, h)));
        app.dispatch(Action::PickerOpen);
        let drawn = rows(&render_buffer(&app.view(), w, h));
        let (row, col) = drawn
            .iter()
            .enumerate()
            .find_map(|(y, line)| {
                let at = line.find("  Warm Pad")?;
                Some((y, line[..at].chars().count() + 2))
            })
            .expect("the item is drawn");
        app.dispatch_pointer(Pointer {
            kind: PointerKind::Down(Button::Left),
            col: u16::try_from(col).unwrap(),
            row: u16::try_from(row).unwrap(),
            mods: Modifiers {
                ctrl: false,
                alt: false,
                shift: false,
            },
            within: None,
        });
        assert_eq!(app.view().picker, None);
        let out = render_view(&app.view(), w, h);
        assert_shows(&out, &["Warm Pad"]);
    }
}

#[test]
fn help_overlay_groups_the_bindings() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let out = render_view(&app.view(), 120, 36);
    assert_shows(
        &out,
        &["Help", "global", "pattern", "space", "Toggle the note"],
    );
}

#[test]
fn help_overlay_has_a_mouse_group_at_100x30_and_120x36() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    for (w, h) in [(100, 30), (120, 36)] {
        let out = render_view(&app.view(), w, h);
        assert_shows(&out, &["mouse", ":mouse off", "--no-mouse", "select text"]);
    }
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
fn a_long_command_line_shows_its_tail_and_the_cursor() {
    let mut app = App::new();
    app.dispatch(Action::CommandOpen);
    let typed = format!("{}END", "x".repeat(150));
    for c in typed.chars() {
        app.dispatch_key(app_core::KeyChord::char(c));
    }
    let out = render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    let last = out.lines().last().unwrap();
    assert!(last.starts_with(":xxx"), "the prompt stays: {last}");
    assert!(last.ends_with("xxxEND\u{2588}"), "tail and cursor: {last}");
    assert_eq!(last.chars().count(), usize::from(MIN_WIDTH) - 1 + 1);
}

#[test]
fn tail_columns_counts_display_width() {
    assert_eq!(tail_columns("abcdef", 3), "def");
    assert_eq!(tail_columns("abc", 10), "abc");
    assert_eq!(tail_columns("abc", 0), "");
    // A wide char is two columns; one that would straddle the cut is dropped.
    assert_eq!(tail_columns("a\u{6f22}b", 2), "b");
    assert_eq!(tail_columns("a\u{6f22}b", 3), "\u{6f22}b");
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
        master_peak_l_db: -20.0,
        master_peak_r_db: -20.0,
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
            render_screen_with_overlay(screen, overlay);
        }
    }
}

fn render_screen_with_overlay(screen: Action, overlay: Option<Action>) {
    let mut app = app_with_steps();
    app.dispatch(screen);
    if let Some(o) = overlay {
        app.dispatch(o);
    }
    render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
}

/// The Arrangement with more tracks than rows, optionally with its help.
fn render_crowded_arrangement(help: bool) -> String {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    app.dispatch(Action::ScreenArrangement);
    for _ in 0..12 {
        app.dispatch_key(":".parse().unwrap());
        for c in "track".chars() {
            app.dispatch_key(app_core::KeyChord::char(c));
        }
        app.dispatch_key("enter".parse().unwrap());
    }
    if help {
        app.dispatch(Action::HelpToggle);
    }
    render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT)
}

#[test]
fn crowded_arrangement_fits_the_minimum_size() {
    let out = render_crowded_arrangement(false);
    assert!(out.contains("13 Track 13"), "{out}");
    render_crowded_arrangement(true);
}

#[test]
fn set_viewport_replaces_grid_rows() {
    let v = viewport(Rect::new(0, 0, 120, 36));
    assert_eq!(usize::from(v.roll_rows), 36 - 3 - 1 - 1 - 3 - 4);
    assert_eq!(usize::from(v.roll_cols), 120 - 2 - 5);
    assert_eq!(
        usize::from(viewport(Rect::new(0, 0, 100, 30)).roll_rows),
        30 - 3 - 1 - 1 - 3 - 4
    );
    assert_eq!(viewport(Rect::new(0, 0, 10, 2)).roll_rows, 1);
    // The app scrolls with what the frontend reports.
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 100, 30)));
    for _ in 0..40 {
        app.dispatch(Action::CursorOctaveDown);
    }
    let view = app.view().roll;
    assert!(view.pitch_top - view.cursor.pitch < 22, "{view:?}");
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
