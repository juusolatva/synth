//! The Instrument screen rendered into a `TestBackend`.

use super::tests::{assert_named_colours, assert_shows, render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH};
use app_core::{Action, App, Mode, ViewSnapshot};
use ratatui::buffer::Buffer;

fn instrument_app() -> App {
    let mut app = App::new();
    app.dispatch(Action::ScreenInstrument);
    app
}

/// Moves the selection to the row whose label starts with `label`.
#[track_caller]
fn select_row(app: &mut App, label: &str) {
    for _ in 0..80 {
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
            "Parameters",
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

#[test]
fn envelope_plot_changes_when_attack_changes() {
    let mut app = instrument_app();
    let before = render_min(&app.view());
    select_row(&mut app, "Amp attack");
    for _ in 0..6 {
        app.dispatch(Action::ParamCoarseUp);
    }
    assert_ne!(before, render_min(&app.view()));
}

#[test]
fn filter_plot_changes_when_cutoff_changes() {
    let mut app = instrument_app();
    select_row(&mut app, "Cutoff");
    let before = render_min(&app.view());
    for _ in 0..6 {
        app.dispatch(Action::ParamCoarseDown);
    }
    assert_ne!(before, render_min(&app.view()));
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
fn too_small_message_at_99x30_on_instrument() {
    let out = render_view(&instrument_app().view(), 99, 30);
    assert!(out.contains("Terminal too small: 99x30"), "{out}");
}
