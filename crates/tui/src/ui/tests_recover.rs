//! The recovery question at the minimum size.

use std::path::Path;
use std::time::Duration;

use app_core::{Action, App, AutosaveConfig, KeyChord, QuestionView};
use ratatui::layout::Rect;

use super::overlay::wrap;
use super::tests::{assert_shows, render_view};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};

fn autosaving(state_dir: &Path) -> App {
    let mut app = App::new();
    app.init_autosave(AutosaveConfig {
        state_dir: Some(state_dir.to_path_buf()),
        delay_ms: 10_000,
    });
    app
}

#[test]
fn a_song_left_unsaved_is_asked_about_at_the_next_start() {
    let dir = std::env::temp_dir().join(format!("synth-tui-{}-recover", std::process::id()));
    let mut app = autosaving(&dir);
    app.dispatch(Action::CommandOpen);
    for c in "bpm 90".chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    app.dispatch_key("enter".parse().unwrap());
    app.terminate();
    assert_eq!(app.finish_autosave(Duration::from_secs(10)), None);
    drop(app);
    let mut app = autosaving(&dir);
    app.check_recovery();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    let out = render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_shows(
        &out,
        &[
            " Unsaved changes found ",
            " untitled song, just now ",
            " 1 track, 1 pattern, 0 notes ",
            " Enter recover   D delete   Esc later ",
            "enter:recover",
        ],
    );
}

/// What stands in the question between its `title` and its `keys`, without
/// spaces and line breaks.
pub(super) fn question_text(out: &str, title: &str, keys: &str) -> String {
    let title = out.lines().find(|row| row.contains(title)).unwrap();
    let left = title.chars().position(|c| c == '┌').unwrap();
    let width = title.chars().skip(left).position(|c| c == '┐').unwrap();
    out.lines()
        .skip_while(|row| *row != title)
        .skip(1)
        .take_while(|row| !row.contains(keys))
        .flat_map(|row| row.chars().skip(left + 1).take(width - 1))
        .filter(|c| !c.is_whitespace())
        .collect()
}

#[test]
fn a_long_path_is_shown_whole() {
    let path = format!("/home/someone/{}/end.song.ron", "music/".repeat(30));
    let mut view = App::new().view();
    view.question = Some(QuestionView {
        title: "Recovery file".to_owned(),
        lines: vec![format!("{path} cannot be read: cannot parse project")],
        keys: "Esc continue",
    });
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    assert_shows(&out, &["Recovery file", "Esc continue"]);
    let shown = question_text(&out, "Recovery file", "Esc continue");
    let whole: String = view.question.unwrap().lines[0].split_whitespace().collect();
    assert_eq!(shown, whole);
}

#[test]
fn a_reason_taller_than_the_screen_is_cut_above_the_keys() {
    let problem = "track \"lead\": pattern 7 does not exist; ";
    let mut view = App::new().view();
    view.question = Some(QuestionView {
        title: "Recovery file".to_owned(),
        lines: vec![format!("x cannot be read: {}", problem.repeat(100))],
        keys: "Esc continue",
    });
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    assert_shows(&out, &["x cannot be read", "\u{2026}", "Esc continue"]);
}

#[test]
fn lines_break_at_spaces_and_long_words_where_they_end() {
    let cases: [(&str, &[&str]); 5] = [
        ("", &[""]),
        ("one two", &["one two"]),
        ("one two three", &["one two", "three"]),
        ("a abcdefghij", &["a", "abcdefgh", "ij"]),
        ("abcdefgh ij", &["abcdefgh", "ij"]),
    ];
    for (text, lines) in cases {
        assert_eq!(wrap(text, 8), lines, "{text:?}");
    }
}
