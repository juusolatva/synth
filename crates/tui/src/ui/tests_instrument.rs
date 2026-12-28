//! The Instrument screen rendered into a `TestBackend`.

use super::tests::{assert_named_colours, assert_shows, render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH};
use app_core::{Action, App, Mode, ViewSnapshot};
use project::edit::Edit;
use project::patch::SoundModel;
use ratatui::buffer::Buffer;

fn instrument_app() -> App {
    let mut app = App::new();
    app.dispatch(Action::ScreenInstrument);
    app
}

/// Moves the selection to the row whose label starts with `label`.
#[track_caller]
fn select_row(app: &mut App, label: &str) {
    // Once for each row of the list, headers included.
    let rows = app
        .view()
        .instrument
        .expect("the Instrument screen")
        .rows
        .len();
    for _ in 0..rows {
        let view = app.view();
        let inst = view.instrument.expect("instrument screen");
        if inst.rows[inst.selected].label.starts_with(label) {
            return;
        }
        app.dispatch(Action::ParamNext);
    }
    panic!("no row {label}");
}

fn render_min(view: &ViewSnapshot) -> Buffer {
    render_buffer(view, MIN_WIDTH, MIN_HEIGHT)
}

fn has_braille(buf: &Buffer) -> bool {
    buf.content.iter().any(|c| {
        c.symbol()
            .chars()
            .any(|ch| ('\u{2800}'..='\u{28ff}').contains(&ch))
    })
}

/// The braille cells of the plot column (right of the parameter list), with
/// their positions, so a change in the list text cannot make plots "differ".
fn plot_cells(buf: &Buffer) -> Vec<(u16, u16, String)> {
    let area = buf.area;
    let mut cells = Vec::new();
    for y in area.top()..area.bottom() {
        for x in area.left() + super::instrument::LIST_WIDTH..area.right() {
            let symbol = buf[(x, y)].symbol();
            if symbol
                .chars()
                .any(|ch| ('\u{2800}'..='\u{28ff}').contains(&ch))
            {
                cells.push((x, y, symbol.to_string()));
            }
        }
    }
    cells
}

fn text(buf: &Buffer) -> String {
    rows(buf).join("\n")
}

#[test]
fn instrument_screen_renders_sections_and_selected_row() {
    let mut app = instrument_app();
    select_row(&mut app, "Cutoff");
    let view = app.view();
    let buf = render_min(&view);
    let out = text(&buf);
    assert_shows(
        &out,
        &[
            "[Sound]  Mod   Channel",
            "\u{2500}\u{2500} FILTER",
            "\u{2500}\u{2500} ENV",
            "Cutoff",
            "Hz",
            "\u{2588}",
        ],
    );
    assert_shows(&out, &["track", "(from Pattern)", "AUD pitch"]);
    let line = rows(&buf)
        .into_iter()
        .position(|r| r.contains("Cutoff"))
        .expect("cutoff row");
    let cell = &buf[(3, u16::try_from(line).unwrap())];
    assert!(
        cell.modifier.contains(ratatui::style::Modifier::REVERSED),
        "selected row is reversed"
    );
}

#[test]
fn instrument_screen_has_plots() {
    let out_buf = render_min(&instrument_app().view());
    assert_shows(&text(&out_buf), &["FILTER", "ENV", "WAVE"]);
    assert!(has_braille(&out_buf), "braille cells drawn");
}

#[test]
fn instrument_screen_fits_100x30() {
    let mut app = instrument_app();
    app.dispatch(Action::ParamEnterValue);
    let out = text(&render_min(&app.view()));
    assert!(!out.contains("too small"), "{out}");
    assert_eq!(out.lines().count(), usize::from(MIN_HEIGHT));
    assert!(
        out.lines()
            .all(|l| l.chars().count() <= usize::from(MIN_WIDTH))
    );
}

#[test]
fn instrument_uses_only_named_colours() {
    let mut app = instrument_app();
    select_row(&mut app, "Cutoff");
    assert_named_colours(&render_min(&app.view()));
    app.dispatch(Action::ParamEnterValue);
    assert_named_colours(&render_min(&app.view()));
}

/// Selects `label`, presses `action` six times and checks that the braille
/// plots changed (not just the list text).
#[track_caller]
fn assert_plots_react(label: &str, action: Action) {
    let mut app = instrument_app();
    select_row(&mut app, label);
    let before = plot_cells(&render_min(&app.view()));
    assert!(!before.is_empty(), "no plot drawn");
    for _ in 0..6 {
        app.dispatch(action);
    }
    assert_ne!(before, plot_cells(&render_min(&app.view())), "{label}");
}

#[test]
fn envelope_plot_changes_when_attack_changes() {
    assert_plots_react("Amp attack", Action::ParamCoarseUp);
}

#[test]
fn filter_plot_changes_when_cutoff_changes() {
    assert_plots_react("Cutoff", Action::ParamCoarseDown);
}

#[test]
fn entry_prompt_visible_in_text_mode() {
    let mut app = instrument_app();
    select_row(&mut app, "Cutoff");
    app.dispatch(Action::ParamEnterValue);
    let view = app.view();
    assert_eq!(view.mode, Mode::Text);
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    assert_shows(&out, &["Cutoff (Hz)> ", "_  enter:set esc:cancel"]);
}

#[test]
fn a_long_entry_keeps_its_tail_cursor_and_hint() {
    let mut app = instrument_app();
    select_row(&mut app, "Cutoff");
    app.dispatch(Action::ParamEnterValue);
    let mut view = app.view();
    let entry = view
        .instrument
        .as_mut()
        .and_then(|i| i.entry.as_mut())
        .unwrap();
    *entry = format!("{}9876", "1".repeat(200));
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    let last = out.lines().last().unwrap();
    assert!(last.ends_with("9876_  enter:set esc:cancel"), "{last}");
}

#[test]
fn too_small_message_at_99x30_on_instrument() {
    let out = render_view(&instrument_app().view(), 99, 30);
    assert!(out.contains("Terminal too small: 99x30"), "{out}");
}

/// An app whose track is a drum track, on the Instrument screen.
fn pad_app() -> App {
    let mut app = App::new();
    app.dispatch(Action::PickerOpen);
    for _ in 0..20 {
        app.dispatch(Action::PickerDown);
    }
    app.dispatch(Action::PickerConfirm);
    app.dispatch(Action::ScreenInstrument);
    app
}

#[test]
fn a_drum_pad_shows_its_header_kit_label_and_hints() {
    let mut app = pad_app();
    app.dispatch(Action::CursorOctaveUp);
    app.dispatch(Action::CursorOctaveUp);
    for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (120, 36)] {
        app.set_viewport(super::viewport(ratatui::layout::Rect::new(0, 0, w, h)));
        let out = render_view(&app.view(), w, h);
        assert_shows(
            &out,
            &[
                "pad Closed Hi-hat  (note 42, 3 of 6)  kit Basic Kit",
                "kit: Basic Kit",
                "K/J:pad",
                "q:quit",
            ],
        );
        assert!(!out.contains("patch:"), "{out}");
    }
}

#[test]
fn a_shared_drum_pad_shows_both_the_share_and_the_audition() {
    let mut view = pad_app().view();
    let inst = view.instrument.as_mut().expect("instrument screen");
    inst.shared_by_tracks = 2;
    inst.audition = Some(36);
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    assert_shows(&out, &["kit Basic Kit  shared by 2 tracks  AUD "]);
}

#[test]
fn the_kit_picker_is_not_cut_off() {
    let mut app = pad_app();
    app.dispatch(Action::PickerOpen);
    for _ in 0..20 {
        app.dispatch(Action::PickerDown);
    }
    let out = render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    assert_shows(
        &out,
        &["Sound  enter:choose esc:cancel", "Crash", "> Synth track"],
    );
}

#[test]
fn the_envelope_caption_names_the_mod_curve_only_while_it_is_drawn() {
    let app = instrument_app();
    let mut view = app.view();
    let out = text(&render_min(&view));
    assert_shows(&out, &["filter (yellow), log time"]);
    let inst = view.instrument.as_mut().expect("the Instrument screen");
    inst.env_mod = inst.env_filter.clone();
    let out = text(&render_min(&view));
    assert_shows(&out, &["filter (yellow), mod (red), log time"]);
}

/// The synth sound of a new song, made a string as a preset load would.
fn string_app() -> App {
    let song = app_core::default_song();
    let mut patch = song.patches[0].clone();
    let mut app = App::with_project(song, None);
    app.dispatch(Action::ScreenInstrument);
    patch.model = SoundModel::String;
    assert!(app.edit("Sound", Edit::SetPatch { patch }, None));
    app
}

#[test]
fn a_string_shows_its_section_and_no_wave_at_100x30() {
    let app = string_app();
    let out = text(&render_min(&app.view()));
    assert_shows(
        &out,
        &[
            "STRING",
            "Decay",
            "Brightness",
            "Pick position",
            "Pickup position",
            "Pick hardness",
            "Palm mute",
            "Beating",
            "Uneven picking",
            "Ringing strings",
            "Feedback",
            "ENV  amp (green)",
            "FILTER  20 Hz",
        ],
    );
    assert!(!out.contains("WAVE"), "{out}");
}
