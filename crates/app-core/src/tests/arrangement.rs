//! The Arrangement screen: cursor, zoom, scroll, follow and the view model.

use project::ids::ClipId;
use project::model::Clip;

use super::{note, press, render, running, type_command};
use crate::{App, ArrangementView, Viewport, default_song};

/// An app on the Arrangement screen with `cols` columns and `tracks` rows.
fn arr_app(cols: u16, tracks: u16) -> App {
    let mut app = App::recording(default_song());
    app.set_viewport(Viewport {
        arr_cols: cols,
        arr_tracks: tracks,
        ..Viewport::default()
    });
    press(&mut app, "1");
    app
}

fn arr(app: &App) -> ArrangementView {
    app.view().arrangement.expect("the Arrangement screen")
}

fn clip(id: u64, start: i64, length: i64) -> Clip {
    Clip {
        id: ClipId(id),
        pattern: project::ids::PatternId(1),
        start,
        length,
        ..Clip::default()
    }
}

#[test]
fn view_exists_only_on_the_arrangement_screen() {
    let mut app = arr_app(80, 8);
    assert!(app.view().arrangement.is_some());
    press(&mut app, "2");
    assert!(app.view().arrangement.is_none());
}

#[test]
fn cursor_moves_by_arr_snap_and_bar() {
    let mut app = arr_app(80, 8);
    press(&mut app, "l");
    assert_eq!(app.ui.arr.cursor_tick, 3840, "the default snap is a bar");
    press(&mut app, "h");
    press(&mut app, "h");
    assert_eq!(app.ui.arr.cursor_tick, 0, "stops at the song start");
    press(&mut app, ",");
    assert_eq!(arr(&app).snap_label, "1/2 bar");
    press(&mut app, "l");
    assert_eq!(app.ui.arr.cursor_tick, 1920);
    press(&mut app, ",");
    press(&mut app, "l");
    assert_eq!(app.ui.arr.cursor_tick, 1920 + 960, "a beat");
    press(&mut app, "L");
    assert_eq!(app.ui.arr.cursor_tick, 2880 + 3840, "H and L move a bar");
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(
        app.ui.arr.cursor_tick, 3840,
        "a coarser snap floors the cursor"
    );
    assert_eq!(app.view().transport.snap_label, "bar");
}

#[test]
fn row_scroll_keeps_cursor_track_visible() {
    let mut app = arr_app(80, 2);
    for _ in 0..3 {
        type_command(&mut app, "track");
    }
    assert_eq!(
        (app.ui.arr.row, app.ui.arr.row_top),
        (3, 2),
        "new track in view"
    );
    let view = arr(&app);
    let shown: Vec<usize> = view.tracks.iter().map(|t| t.index).collect();
    assert_eq!(shown, [2, 3], "only the rows that fit");
    for expected_top in [2, 2, 1, 0] {
        assert!(app.ui.arr.row >= app.ui.arr.row_top);
        assert!(app.ui.arr.row < app.ui.arr.row_top + 2);
        assert_eq!(app.ui.arr.row_top, expected_top);
        press(&mut app, "k");
    }
    press(&mut app, "k");
    assert_eq!(app.ui.arr.row, 0, "stops at the first track");
    for _ in 0..9 {
        press(&mut app, "j");
    }
    assert_eq!(app.ui.arr.row, 3, "stops at the last track");
}

#[test]
fn arrangement_row_move_sets_ui_track() {
    let mut app = arr_app(80, 8);
    type_command(&mut app, "track");
    press(&mut app, "k");
    assert_eq!(app.ui.track, Some(app.project.tracks[0].id));
    press(&mut app, "j");
    assert_eq!(app.ui.track, Some(app.project.tracks[1].id));
    assert_eq!(app.edited_track().map(|t| t.id), app.ui.track);
    press(&mut app, "2");
    assert_eq!(app.edited_track().map(|t| t.id), app.ui.track);
}

#[test]
fn zoom_levels_clamp() {
    let mut app = arr_app(80, 8);
    assert_eq!(arr(&app).ticks_per_col, 120);
    for _ in 0..10 {
        press(&mut app, "z");
    }
    assert_eq!(arr(&app).ticks_per_col, 60);
    for _ in 0..10 {
        press(&mut app, "Z");
    }
    assert_eq!(arr(&app).ticks_per_col, 3840);
    press(&mut app, "z");
    assert_eq!(arr(&app).ticks_per_col, 1920);
}

#[test]
fn zoom_keeps_the_cursor_column() {
    let mut app = arr_app(40, 8);
    for _ in 0..3 {
        press(&mut app, "l");
    }
    let before = arr(&app).cursor_col;
    press(&mut app, "Z");
    assert_eq!(arr(&app).cursor_col, before);
    press(&mut app, "z");
    assert_eq!(arr(&app).cursor_col, before);
}

#[test]
fn the_cursor_cell_stays_on_screen() {
    // 40 columns of 120 ticks show 1.25 bars: moving by bars must scroll.
    let mut app = arr_app(40, 8);
    for _ in 0..5 {
        press(&mut app, "l");
        let view = arr(&app);
        let cell_end = i64::from(view.cursor_col.unwrap()) + 32;
        assert!(cell_end <= 40 + 1, "{view:?}");
    }
    assert!(app.ui.arr.scroll_tick > 0);
    assert_eq!(app.ui.arr.scroll_tick % 120, 0);
}

#[test]
fn follow_page_flips_when_playhead_leaves_view() {
    let (mut app, mut engine) = running(default_song());
    app.set_viewport(Viewport {
        arr_cols: 20,
        ..Viewport::default()
    });
    press(&mut app, "1");
    press(&mut app, "space");
    render(&mut engine, 3 * 24_000); // three beats: tick ~2880, window 2400
    app.tick(16);
    assert_eq!(app.ui.arr.scroll_tick, 2400, "the page of the playhead");
    let playhead = app.view().transport.playhead_tick;
    let view = arr(&app);
    assert_eq!(
        view.playhead_col,
        Some(u16::try_from((playhead - 2400) / 120).unwrap())
    );
    assert!(view.follow);
}

#[test]
fn follow_off_does_not_scroll() {
    let (mut app, mut engine) = running(default_song());
    app.set_viewport(Viewport {
        arr_cols: 20,
        ..Viewport::default()
    });
    press(&mut app, "1");
    press(&mut app, "F");
    assert!(!arr(&app).follow);
    press(&mut app, "space");
    render(&mut engine, 3 * 24_000);
    app.tick(16);
    assert_eq!(app.ui.arr.scroll_tick, 0);
}

#[test]
fn playhead_col_uses_tick() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "1");
    assert_eq!(arr(&app).playhead_col, Some(0));
    press(&mut app, "space");
    render(&mut engine, 24_000); // one beat
    app.tick(16);
    let view = arr(&app);
    let tick = app.view().transport.playhead_tick;
    assert!((960..1100).contains(&tick), "{tick}");
    assert_eq!(view.playhead_col, Some(u16::try_from(tick / 120).unwrap()));
}

#[test]
fn arrangement_view_windows_clips() {
    let mut app = arr_app(20, 1);
    type_command(&mut app, "track");
    press(&mut app, "k");
    app.project.tracks[0].clips = vec![
        clip(10, 0, 1000),
        clip(11, 5000, 1000),
        clip(12, 7000, 1000),
        clip(13, 20_000, 1000),
    ];
    app.ui.arr.scroll_tick = 4800; // shows ticks 4800..7200
    let view = arr(&app);
    assert_eq!(view.tracks.len(), 1, "one row fits");
    let clips = &view.tracks[0].clips;
    let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
    assert_eq!(ids, [11, 12], "only the clips that touch the window");
    assert_eq!((clips[0].start_eighths, clips[0].end_eighths), (13, 80));
    assert!(!clips[0].cut_left && !clips[0].cut_right);
    assert_eq!(
        clips[1].start_eighths,
        8 * 2200 / 120 + 1,
        "rounded to an eighth"
    );
    assert_eq!(clips[1].end_eighths, 160, "clamped to the window");
    assert!(clips[1].cut_right && !clips[1].cut_left);
    assert_eq!(clips[0].label, "Pattern 1");
    app.ui.arr.scroll_tick = 600;
    let cut = &arr(&app).tracks[0].clips[0];
    assert!(cut.cut_left && cut.start_eighths == 0, "{cut:?}");
}

/// A 1-bar pattern with one 1/16 note on tick 0, a clip of 4 bars, 8 columns
/// per bar (480 ticks per column).
fn tiled_app() -> App {
    let mut app = arr_app(40, 8);
    app.project.patterns[0].length = 3840;
    app.project.patterns[0].notes = vec![note(1, 0, 240, 60)];
    app.project.tracks[0].clips = vec![clip(10, 0, 4 * 3840)];
    for _ in 0..3 {
        press(&mut app, "z");
        press(&mut app, "Z");
    }
    app.ui.arr.zoom_index = 3;
    app
}

#[test]
fn clip_preview_masks_tile_over_pattern_length() {
    let app = tiled_app();
    let view = arr(&app);
    assert_eq!(view.ticks_per_col, 480);
    let clip = &view.tracks[0].clips[0];
    assert_eq!((clip.start_eighths, clip.end_eighths), (0, 4 * 8 * 8));
    assert_eq!(clip.preview.len(), 32);
    for (col, mask) in clip.preview.iter().enumerate() {
        // 240 ticks fill the left dot column of the first cell of each bar;
        // a single pitch sits on the second dot row.
        let expected = if col % 8 == 0 { 0x02 } else { 0 };
        assert_eq!(*mask, expected, "column {col}");
    }
}

#[test]
fn clip_preview_follows_the_clip_offset_and_pitch_range() {
    let mut app = tiled_app();
    app.project.patterns[0].notes = vec![note(1, 0, 480, 60), note(2, 480, 480, 72)];
    app.project.tracks[0].clips[0].offset = 480;
    let preview = arr(&app).tracks[0].clips[0].preview.clone();
    // Offset one column: the high note (top dot row, both dots) starts the
    // clip, the low note (bottom row) is the last column of each repeat.
    assert_eq!(preview[0], 0x01 | 0x08, "high note, top row");
    assert_eq!(preview[7], 0x40 | 0x80, "low note, bottom row");
    assert_eq!(preview[8], 0x01 | 0x08, "the next repeat");
    assert_eq!(preview[1], 0);
}

#[test]
fn clip_status_text_names_pattern_bar_length_and_current_pattern() {
    let mut app = arr_app(80, 8);
    assert_eq!(arr(&app).clip_status, "clip: Pattern 1 (bar 1.1, 4 bars)");
    assert!(
        app.view()
            .status
            .contains("clip: Pattern 1 (bar 1.1, 4 bars)")
    );
    assert!(
        app.view().status.contains("pat: Pattern 1"),
        "{}",
        app.view().status
    );
    app.project.tracks[0].clips = vec![clip(10, 3840 + 960, 5760)];
    app.ui.arr.cursor_tick = 3840;
    assert_eq!(arr(&app).clip_status, "no clip", "before the clip's start");
    app.ui.arr.snap_index = 2;
    app.ui.arr.cursor_tick = 3840 + 960;
    assert_eq!(arr(&app).clip_status, "clip: Pattern 1 (bar 2.2, 1.5 bars)");
    app.ui.arr.row = 99;
    assert_eq!(arr(&app).clip_status, "no clip", "no such track");
}

#[test]
fn loop_and_ruler_are_in_window_columns() {
    let mut app = arr_app(40, 8);
    app.project.loop_region = Some(project::model::LoopRegion {
        start: 3840,
        end: 7680,
    });
    let view = arr(&app);
    assert_eq!(view.loop_cols, Some((32, 64)));
    let bars: Vec<(u16, &str)> = view
        .ruler
        .iter()
        .map(|m| (m.col, m.label.as_str()))
        .collect();
    assert_eq!(bars, [(0, "1"), (32, "2")], "bars only at this zoom");
    app.ui.arr.scroll_tick = 12_000;
    assert_eq!(arr(&app).loop_cols, None, "off screen");
    app.ui.arr.zoom_index = 0;
    app.ui.arr.scroll_tick = 0;
    let labels: Vec<String> = arr(&app).ruler.iter().map(|m| m.label.clone()).collect();
    assert_eq!(labels, ["1", "2", "3"], "beat marks at 60 ticks per column");
}

#[test]
fn every_arrangement_action_is_bound_on_the_arrangement_scope() {
    let km = crate::Keymap::default_keymap();
    for action in [
        crate::Action::ArrLeft,
        crate::Action::ArrRight,
        crate::Action::ArrUp,
        crate::Action::ArrDown,
        crate::Action::ArrBarLeft,
        crate::Action::ArrBarRight,
        crate::Action::ArrSnapNext,
        crate::Action::ArrSnapPrev,
        crate::Action::ArrZoomIn,
        crate::Action::ArrZoomOut,
    ] {
        assert!(km.is_bound(action), "{action}");
    }
}

#[test]
fn a_resize_keeps_the_arrangement_cursor_visible() {
    let mut app = arr_app(80, 8);
    for _ in 0..2 {
        press(&mut app, "l");
    }
    app.set_viewport(Viewport {
        arr_cols: 40,
        ..Viewport::default()
    });
    let view = arr(&app);
    assert!(view.cursor_col.unwrap() < 40, "{view:?}");
}

#[test]
fn cursor_is_hidden_when_follow_scrolls_it_out_of_the_window() {
    let (mut app, mut engine) = running(default_song());
    app.set_viewport(Viewport {
        arr_cols: 20,
        ..Viewport::default()
    });
    press(&mut app, "1");
    assert!(arr(&app).cursor_col.is_some());
    press(&mut app, "space");
    render(&mut engine, 3 * 24_000);
    app.tick(16);
    assert_eq!(app.ui.arr.scroll_tick, 2400);
    assert_eq!(arr(&app).cursor_col, None);
}

#[test]
fn entering_the_arrangement_keeps_the_track_edited_on_the_pattern_screen() {
    let mut app = arr_app(80, 8);
    type_command(&mut app, "track");
    press(&mut app, "k");
    press(&mut app, "2");
    app.ui.track = Some(app.project.tracks[1].id);
    app.ui.arr.row = 0;
    press(&mut app, "1");
    assert_eq!(app.ui.arr.row, 1, "the row follows the edited track");
    press(&mut app, "2");
    let second = app.project.tracks[1].id;
    assert_eq!(
        (app.ui.track, app.edited_track().map(|t| t.id)),
        (Some(second), Some(second))
    );
    assert_eq!(app.ui.arr.row, 1);
}

#[test]
fn cycling_the_pattern_on_the_pattern_screen_moves_the_arrangement_row() {
    let mut app = arr_app(80, 8);
    type_command(&mut app, "track");
    type_command(&mut app, "newpat");
    app.project.tracks[1].clips = vec![clip(77, 0, 3840)];
    app.project.tracks[1].clips[0].pattern = app.project.patterns[1].id;
    app.project.tracks[0].clips.clear();
    press(&mut app, "2");
    app.ui.arr.row = 0;
    app.ui.pattern = Some(app.project.patterns[0].id);
    press(&mut app, "}");
    assert_eq!(app.ui.arr.row, 1);
    assert_eq!(app.ui.track, Some(app.project.tracks[1].id));
}

#[test]
fn moving_to_a_track_with_a_smaller_patch_keeps_a_parameter_selected() {
    let mut app = arr_app(80, 8);
    type_command(&mut app, "track");
    app.project.patches[1].oscs.truncate(1);
    press(&mut app, "k");
    let rows = project::patch_param::rows_for(&app.project.patches[0]).count();
    app.ui.instrument.row = rows - 1;
    assert!(app.selected_param().is_some());
    press(&mut app, "j");
    assert!(app.ui.instrument.row < rows - 1);
    assert!(app.selected_param().is_some());
}
