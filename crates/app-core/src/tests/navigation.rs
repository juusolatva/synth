//! Cursor, scrolling, screens and pattern navigation.

use engine::Command;
use project::demo::demo_song;

use super::{press, sent, steps};
use crate::view::{AudioView, Screen};
use crate::{App, Viewport, default_song};

#[test]
fn a_new_app_starts_on_the_pattern_screen() {
    let app = App::new();
    assert!(!app.should_quit());
    let v = app.view();
    assert_eq!(v.screen, Screen::Pattern);
    assert_eq!(v.audio, AudioView::Disabled);
    assert_eq!(v.title, "Untitled");
    assert_eq!(steps(&app), 64, "a new song has a 4-bar pattern");
    assert_eq!(v.roll.cursor.pitch, 60);
    assert_eq!(v.patch_name, "Init");
    assert!(v.status.contains("q:quit"), "{}", v.status);
}

#[test]
fn cursor_moves_clamp_and_page_by_bars() {
    let mut app = App::new();
    press(&mut app, "h");
    assert_eq!(app.ui.roll.cursor_tick, 0);
    press(&mut app, "L");
    assert_eq!(app.ui.roll.cursor_tick, 3840, "one bar is 16 steps");
    for _ in 0..3 {
        press(&mut app, "L");
    }
    assert_eq!(
        app.ui.roll.cursor_tick, 15120,
        "four bars are 64 steps: clamped to the last"
    );
    press(&mut app, "left");
    assert_eq!(app.ui.roll.cursor_tick, 14880);
    press(&mut app, "H");
    assert_eq!(app.ui.roll.cursor_tick, 11040);
    for _ in 0..3 {
        press(&mut app, "H");
    }
    assert_eq!(app.ui.roll.cursor_tick, 0, "clamped to the first");
    press(&mut app, "l");
    assert_eq!(app.ui.roll.cursor_tick, 240);
    press(&mut app, "k");
    assert_eq!(app.ui.roll.cursor_pitch, 61);
    press(&mut app, "j");
    press(&mut app, "down");
    assert_eq!(app.ui.roll.cursor_pitch, 59);
    press(&mut app, "K");
    assert_eq!(app.ui.roll.cursor_pitch, 71);
    for _ in 0..12 {
        press(&mut app, "K");
    }
    assert_eq!(app.ui.roll.cursor_pitch, 127);
    for _ in 0..12 {
        press(&mut app, "J");
    }
    assert_eq!(app.ui.roll.cursor_pitch, 0);
}

#[test]
fn the_grid_scrolls_to_keep_the_cursor_visible() {
    let mut app = App::new();
    app.set_viewport(Viewport {
        roll_rows: 10,
        ..Viewport::default()
    });
    for _ in 0..40 {
        press(&mut app, "k");
        let g = app.view().roll;
        assert!(g.cursor.pitch <= g.pitch_top && g.pitch_top - g.cursor.pitch < 10);
    }
    for _ in 0..80 {
        press(&mut app, "j");
        let g = app.view().roll;
        assert!(g.cursor.pitch <= g.pitch_top && g.pitch_top - g.cursor.pitch < 10);
    }
}

#[test]
fn screens_switch_with_digits_and_tab() {
    let mut app = App::new();
    press(&mut app, "4");
    assert_eq!(app.view().screen, Screen::Mixer);
    press(&mut app, "tab");
    assert_eq!(app.view().screen, Screen::Arrangement);
    press(&mut app, "shift-tab");
    assert_eq!(app.view().screen, Screen::Mixer);
    press(&mut app, "3");
    assert_eq!(app.view().screen, Screen::Instrument);
    press(&mut app, "1");
    assert_eq!(app.view().screen, Screen::Arrangement);
    press(&mut app, "2");
    assert_eq!(app.view().screen, Screen::Pattern);
    // Pattern keys do nothing on another screen.
    press(&mut app, "1");
    press(&mut app, "enter");
    assert!(!app.is_dirty());
}

#[test]
fn pattern_keys_cycle_through_the_patterns() {
    let mut p = default_song();
    let mut second = p.patterns[0].clone();
    second.id = project::ids::PatternId(9);
    second.name = "Second".into();
    second.length = 1920;
    p.patterns.push(second);
    let mut app = App::recording(p);
    press(&mut app, "}");
    let g = app.view().roll;
    assert_eq!(
        (g.pattern_name.as_deref(), steps(&app)),
        (Some("Second"), 8)
    );
    press(&mut app, "}");
    assert_eq!(app.view().roll.pattern_name.as_deref(), Some("Pattern 1"));
    press(&mut app, "{");
    assert_eq!(app.view().roll.pattern_name.as_deref(), Some("Second"));
    // The cursor stays inside the shorter pattern.
    press(&mut app, "{");
    press(&mut app, "L");
    assert_eq!(app.ui.roll.cursor_tick, 3840);
    press(&mut app, "{");
    assert_eq!(
        app.ui.roll.cursor_tick, 1680,
        "the cursor is clamped when it no longer fits"
    );
}

#[test]
fn a_loaded_song_starts_on_its_first_clip_pattern_and_highest_note() {
    let app = App::with_project(demo_song(), Some("demo.song.ron".into()));
    let v = app.view();
    let first_clip_pattern = app.project.tracks[0].clips[0].pattern;
    assert_eq!(app.ui.pattern, Some(first_clip_pattern));
    let highest = app
        .edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| n.pitch)
        .max()
        .unwrap();
    assert_eq!(v.roll.cursor.pitch, highest);
    assert_eq!(
        v.title,
        "Demo (demo.song.ron)".replace("Demo", &app.project.meta.title)
    );
    assert!(!v.roll.notes.is_empty());
}

#[test]
fn quit_keys_quit_and_fade_the_engine_out() {
    let mut app = App::recording(default_song());
    press(&mut app, "q");
    assert!(app.should_quit());
    assert_eq!(sent(&app).last(), Some(&Command::Panic));
    let mut app = App::new();
    press(&mut app, "ctrl-c");
    assert!(app.should_quit());
}

/// The status line of an app whose body is `width` columns wide.
fn footer(app: &mut App, width: u16) -> String {
    let mut viewport = crate::Viewport::default();
    viewport.body.w = width;
    app.set_viewport(viewport);
    app.view().status
}

#[test]
fn footer_hints_fit_the_width_with_wide_names() {
    use unicode_width::UnicodeWidthStr;
    let mut app = App::new();
    press(&mut app, "1");
    app.project.patterns[0].name = "\u{97f3}\u{697d}\u{97f3}\u{697d}".to_owned();
    let line = footer(&mut app, 100);
    assert!(line.ends_with("?:help  q:quit"), "{line}");
    assert!(line.contains("n:new clip"), "{line}");
    assert!(line.width() <= 100, "{} columns: {line}", line.width());
}

#[test]
fn footer_follows_a_remapped_key() {
    let mut app = App::new();
    let old = app.keymap.to_toml();
    let toml = old.replace("\nq = \"quit\"\n", "\nW = \"quit\"\n");
    assert_ne!(toml, old, "the quit key was remapped");
    app.keymap = crate::Keymap::from_toml(&toml).unwrap();
    let line = footer(&mut app, 100);
    assert!(line.ends_with("?:help  W:quit"), "{line}");
}

#[test]
fn footer_offers_solo_only_where_it_works() {
    let mut app = App::new();
    press(&mut app, "4");
    assert!(footer(&mut app, 120).contains("s:solo"));
    press(&mut app, "o");
    assert!(!footer(&mut app, 120).contains("s:solo"), "key-only track");
    press(&mut app, "R");
    assert!(!footer(&mut app, 120).contains("s:solo"), "return");
}

#[test]
fn footer_says_how_to_move_a_selection() {
    let mut app = App::new();
    app.init_mouse(true);
    app.ui.status = None;
    press(&mut app, "v");
    let line = footer(&mut app, 100);
    for hint in ["drag/S-arrows:move", "y:copy", "x:delete", "q:quit"] {
        assert!(line.contains(hint), "{hint} in {line}");
    }
    app.init_mouse(false);
    app.ui.status = None;
    assert!(footer(&mut app, 100).contains("  S-arrows:move"));
}
