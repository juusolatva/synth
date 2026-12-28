//! The picker with the user's own sounds, the name prompt and the question,
//! at the minimum size.

use std::path::{Path, PathBuf};

use app_core::{Action, App, KeyChord, PresetConfig};
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::tests::{assert_shows, render_buffer, render_view, rows};
use super::tests_recover::question_text;
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};

fn press(app: &mut App, key: &str) {
    app.dispatch_key(key.parse().unwrap());
}

/// An app on the Instrument screen, with the user's presets in `dir`.
fn app_in(dir: &Path) -> App {
    let mut app = App::new();
    app.init_presets(PresetConfig {
        dir: Some(dir.to_owned()),
    });
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    app.dispatch(Action::ScreenInstrument);
    app
}

/// Such an app with a folder of its own, and the folder.
fn app_with_folder(test: &str) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("synth-tui-{}-{test}", std::process::id()));
    (app_in(&dir), dir)
}

fn save_as(app: &mut App, name: &str) {
    press(app, "w");
    press(app, "ctrl-u");
    for c in name.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(app, "enter");
}

fn drawn(app: &App) -> String {
    render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT)
}

/// The row of `out` that holds `text`.
fn row<'a>(out: &'a str, text: &str) -> &'a str {
    let found = out.lines().find(|line| line.contains(text));
    found.unwrap_or_else(|| panic!("{text} in\n{out}"))
}

/// The part of a row that lies in the picker, found by its mark: a long list
/// reaches up to the tabs, which have bars of their own.
fn inside<'a>(row: &'a str, mark: &str) -> &'a str {
    let mut parts = row.split('\u{2502}');
    parts.find(|part| part.contains(mark)).unwrap_or_default()
}

#[test]
fn own_sounds_are_marked_and_the_longest_names_are_whole() {
    let (mut app, dir) = app_with_folder("marks");
    let long = "W".repeat(32);
    save_as(&mut app, &long);
    let file = format!("{}.ron", "f".repeat(60));
    std::fs::write(dir.join("presets").join(file), "").unwrap();
    // Another app, whose status row has no message beside the hints.
    let mut app = app_in(&dir);
    press(&mut app, "p");
    press(&mut app, "j");
    let out = drawn(&app);
    std::fs::remove_dir_all(dir).unwrap();
    let own = row(&out, &long);
    assert!(own.contains(&format!("> {long} ")), "{own}");
    assert!(inside(own, "yours").ends_with(" yours "), "{own}");
    let broken = row(&out, "\u{2026}");
    let shown = inside(broken, "unreadable");
    assert!(shown.ends_with("f\u{2026}  unreadable "), "{broken}");
    assert_shows(&out, &["  Init", "  Saw Lead", "r:rename  D:delete"]);
}

#[test]
fn a_list_longer_than_the_screen_leaves_the_status_line() {
    let (mut app, dir) = app_with_folder("long");
    for n in 0..30 {
        save_as(&mut app, &format!("Sound {n}"));
    }
    std::fs::write(dir.join("presets/zz.ron"), "no").unwrap();
    let mut app = app_in(&dir);
    press(&mut app, "p");
    for _ in 0..31 {
        press(&mut app, "j");
    }
    press(&mut app, "enter");
    let out = drawn(&app);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(row(&out, "> zz.ron").contains("unreadable"));
    let status = out.lines().last().unwrap_or_default();
    assert!(status.contains("zz.ron: cannot parse preset: "), "{status}");
    assert!(!status.contains('\u{2518}'), "{status}");
}

#[test]
fn the_prompt_shows_the_end_of_the_name_and_why_it_was_refused() {
    let (mut app, _) = app_with_folder("prompt");
    press(&mut app, "w");
    let out = drawn(&app);
    let line = out.lines().last().unwrap_or_default();
    let keys = "enter:ok ctrl-u:clear esc:cancel";
    assert_eq!(
        line.trim_end(),
        format!("Save sound as: Init 2\u{2588}  {keys}")
    );
    save_as(&mut app, "");
    press(&mut app, "esc");
    save_as(&mut app, "Closed Hi-hat");
    let out = drawn(&app);
    let line = out.lines().last().unwrap_or_default();
    let why = "Closed Hi-hat is one of the program's own names";
    assert_eq!(
        line.trim_end(),
        format!("Save sound as: Closed Hi-hat\u{2588}  {why}")
    );
    press(&mut app, "esc");
    save_as(&mut app, &format!("{}end", "x".repeat(100)));
    let out = drawn(&app);
    let line = out.lines().last().unwrap_or_default();
    assert!(
        line.contains("xend\u{2588}  at most 32 characters"),
        "{line}"
    );
}

#[test]
fn the_question_names_the_sound_and_its_file() {
    let (mut app, dir) = app_with_folder("question");
    save_as(&mut app, "Bass");
    save_as(&mut app, "bass");
    let out = drawn(&app);
    let path = dir.join("presets/bass.ron").display().to_string();
    std::fs::remove_dir_all(dir).unwrap();
    let keys = " y replace   n another name ";
    assert_shows(&out, &[" Replace this sound? ", keys, "y:yes  n:no"]);
    // The path is as long as that of the temporary folder, so it may wrap.
    let shown = question_text(&out, "Replace this sound?", keys);
    let lines = [
        "Bass",
        &path,
        "The saved one is lost. Songs that use it keep their copy.",
    ];
    let whole = lines.concat().replace(' ', "");
    assert_eq!(shown, whole);
}

#[test]
fn a_row_of_wide_letters_keeps_its_mark_and_is_highlighted() {
    let (mut app, dir) = app_with_folder("wide");
    save_as(&mut app, &"\u{97f3}".repeat(32));
    press(&mut app, "p");
    let buffer = render_buffer(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    std::fs::remove_dir_all(dir).unwrap();
    let rows = rows(&buffer);
    let y = rows.iter().position(|row| row.contains("yours")).unwrap();
    let inside = inside(&rows[y], "yours");
    assert!(inside.starts_with("> \u{97f3}"), "{inside}");
    assert!(inside.ends_with("\u{2026}  yours "), "{inside}");
    let reversed = |y: usize| {
        let cell = &buffer[(MIN_WIDTH / 2, u16::try_from(y).unwrap())];
        cell.modifier.contains(Modifier::REVERSED)
    };
    assert_eq!([y - 1, y, y + 1].map(reversed), [false, true, false]);
}
