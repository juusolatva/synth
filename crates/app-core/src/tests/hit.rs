//! The pointer hit-tests of the Arrangement and Mixer screens (M12b S2):
//! each is the inverse of what the renderer draws from the same geometry.

use std::collections::HashMap;

use super::mixer_screen::mixer_app;
use super::press;
use crate::{
    App, ArrGeom, ArrangementView, CellRect, ClipPart, LoopEnd, MixerHit, MixerViewport, PanThumb,
    Target, Viewport, default_song, fader_cap_row, fader_db_at_row, hit_arr, hit_mixer,
    loop_marker_cols, scale_fill,
};

/// The body below the transport (3 rows) and tabs (1) of a `w` x `h`
/// terminal, as `tui` reports it.
pub(super) fn body_of(w: u16, h: u16) -> CellRect {
    CellRect::new(0, 4, w, h - 5)
}

pub(super) const SIZES: [(u16, u16); 2] = [(100, 30), (120, 36)];

pub(super) fn set_body(app: &mut App, body: CellRect) {
    let (cols, tracks) = ArrGeom::new(body).viewport_counts();
    app.set_viewport(Viewport {
        arr_cols: cols,
        arr_tracks: tracks,
        mixer: MixerViewport::fit(body),
        body,
        ..Viewport::default()
    });
}

type Painted = HashMap<(u16, u16), MixerHit>;

/// The text rows and the pan cells of a strip.
fn paint_top(layout: &crate::MixerLayout, cells: &mut Painted) {
    let rows = &layout.rows;
    for col in 0..layout.strip_width {
        cells.insert((col, rows.name), MixerHit::Name);
        cells.insert((col, rows.flags), MixerHit::Flags);
        cells.insert((col, rows.db), MixerHit::Db);
    }
    for (i, col) in (u16::from(layout.pan_cols.0)..=u16::from(layout.pan_cols.1)).enumerate() {
        cells.insert((col, rows.pan), MixerHit::Pan(u8::try_from(i).unwrap()));
    }
}

/// The insert and send slot rows.
fn paint_slots(layout: &crate::MixerLayout, cells: &mut Painted) {
    let rows = &layout.rows;
    let inserts = (rows.insert_first..rows.send_first).enumerate();
    let sends = (rows.send_first..rows.meter_top).enumerate();
    for col in 0..layout.strip_width {
        for (n, row) in inserts.clone() {
            cells.insert((col, row), MixerHit::Insert(u8::try_from(n).unwrap()));
        }
        for (n, row) in sends.clone() {
            cells.insert((col, row), MixerHit::Send(u8::try_from(n).unwrap()));
        }
    }
}

/// The meter columns and the fader column.
fn paint_meter(layout: &crate::MixerLayout, cells: &mut Painted) {
    let rows = &layout.rows;
    let meter_cols = [layout.meter_cols.0, layout.meter_cols.1, layout.gr_col].map(u16::from);
    for col in meter_cols {
        for row in rows.meter_top..rows.meter_top + rows.meter_rows {
            cells.insert((col, row), MixerHit::Meter);
        }
    }
    for n in 0..layout.fader_rows() {
        let at = (
            u16::from(layout.fader_col),
            rows.meter_top + 1 + u16::from(n),
        );
        cells.insert(at, MixerHit::Fader(n));
    }
}

/// The cells of a strip the layout gives a meaning, painted from the
/// layout's own fields (not by calling `hit`).
fn painted(app: &App) -> Painted {
    let layout = app.view().mixer.unwrap().layout;
    let mut cells = Painted::new();
    paint_top(&layout, &mut cells);
    paint_slots(&layout, &mut cells);
    paint_meter(&layout, &mut cells);
    cells
}

#[test]
fn mixer_hit_inverts_every_layout_cell() {
    for (w, h) in SIZES {
        let body = body_of(w, h);
        let mut app = mixer_app(3, 2, 8);
        set_body(&mut app, body);
        let view = app.view().mixer.unwrap();
        let layout = &view.layout;
        let (x0, y0) = (body.x + layout.origin.0, body.y + layout.origin.1);
        let expected = painted(&app);
        let height = layout.rows.meter_top + layout.rows.meter_rows + 1;
        let starts = (0..view.strips.len())
            .map(|i| {
                (
                    Some(i),
                    layout.first_strip_x + u16::try_from(i).unwrap() * layout.strip_pitch,
                )
            })
            .chain([(None, layout.master_x)]);
        for (strip, start) in starts {
            let id = strip.map_or(view.master.id, |i| view.strips[i].id);
            for col in 0..layout.strip_pitch {
                for row in 0..height {
                    let got = hit_mixer(body, &view, (x0 + start + col, y0 + row));
                    let want = expected
                        .get(&(col, row))
                        .filter(|_| col < layout.strip_width)
                        .map(|hit| Target::Mixer {
                            strip: id,
                            hit: *hit,
                        });
                    assert_eq!(got, want, "{w}x{h} strip {strip:?} cell ({col},{row})");
                }
            }
        }
    }
}

#[test]
fn mixer_border_and_outside_cells_hit_nothing() {
    let body = body_of(100, 30);
    let mut app = mixer_app(2, 0, 8);
    set_body(&mut app, body);
    let view = app.view().mixer.unwrap();
    for cell in [
        (0, 4),
        (0, 5),
        (1, 4),
        (99, 6),
        (50, 28),
        (50, 29),
        (200, 200),
    ] {
        assert_eq!(hit_mixer(body, &view, cell), None, "{cell:?}");
    }
    assert_eq!(hit_mixer(CellRect::default(), &view, (0, 0)), None);
}

#[test]
fn mixer_editor_cells_hit_editor() {
    let body = body_of(120, 36);
    let mut app = mixer_app(2, 0, 8);
    set_body(&mut app, body);
    press(&mut app, "a");
    for key in ["j", "j", "enter", "e"] {
        press(&mut app, key);
    }
    let view = app.view().mixer.unwrap();
    assert!(view.editor.is_some(), "the editor is open");
    let layout = &view.layout;
    let left = body.x + layout.origin.0 + layout.editor_x.unwrap();
    let top = body.y + layout.origin.1;
    let height = layout.rows.meter_top + layout.rows.meter_rows;
    let cursor = view.strips.iter().find(|s| s.selected).unwrap().id;
    for (dx, dy) in [(0, 0), (5, 3), (layout.editor_width - 1, height - 1)] {
        let got = hit_mixer(body, &view, (left + dx, top + dy));
        let want = Target::Mixer {
            strip: cursor,
            hit: MixerHit::Editor,
        };
        assert_eq!(got, Some(want), "editor cell ({dx},{dy})");
    }
    let below = hit_mixer(body, &view, (left, top + height));
    assert_eq!(below, None, "the detail line is not the editor");
    let master = hit_mixer(
        body,
        &view,
        (body.x + layout.origin.0 + layout.master_x, top),
    );
    assert!(matches!(
        master,
        Some(Target::Mixer {
            hit: MixerHit::Name,
            ..
        })
    ));
}

#[test]
fn fader_and_pan_roundtrip() {
    for (w, h) in SIZES {
        let body = body_of(w, h);
        let mut app = mixer_app(2, 0, 8);
        set_body(&mut app, body);
        let view = app.view().mixer.unwrap();
        let layout = &view.layout;
        let rows = layout.fader_rows();
        let (x0, y0) = (body.x + layout.origin.0, body.y + layout.origin.1);
        for row in 0..rows {
            let cell = (
                x0 + u16::from(layout.fader_col),
                y0 + layout.rows.meter_top + 1 + u16::from(row),
            );
            let Some(Target::Mixer {
                hit: MixerHit::Fader(got),
                ..
            }) = hit_mixer(body, &view, cell)
            else {
                panic!("fader row {row} is not a fader cell");
            };
            assert_eq!(got, row);
            let db = fader_db_at_row(got, rows);
            assert_eq!(fader_cap_row(scale_fill(db), rows), row, "{w}x{h}");
        }
        for n in 0..=PanThumb::LAST {
            let cell = (
                x0 + u16::from(layout.pan_cols.0) + u16::from(n),
                y0 + layout.rows.pan,
            );
            let Some(Target::Mixer {
                hit: MixerHit::Pan(got),
                ..
            }) = hit_mixer(body, &view, cell)
            else {
                panic!("pan cell {n} is not a pan cell");
            };
            assert_eq!(PanThumb::of(PanThumb(got).pan()), PanThumb(n));
        }
    }
}

/// An Arrangement view of the default song at `w` x `h`.
fn arr_view(w: u16, h: u16) -> (CellRect, ArrangementView) {
    let body = body_of(w, h);
    let mut app = App::recording(default_song());
    set_body(&mut app, body);
    press(&mut app, "1");
    (body, app.view().arrangement.unwrap())
}

#[test]
fn arr_hit_targets_follow_header_ruler_clip_and_empty_cells() {
    let (body, mut view) = arr_view(120, 36);
    // The default clip runs past the window: shorten it to 20 columns.
    let clip = &mut view.tracks[0].clips[0];
    (clip.end_eighths, clip.cut_right) = (160, false);
    let geom = ArrGeom::new(body);
    let (lanes, per_col) = (geom.lanes(), view.ticks_per_col);
    let at = |col: u16, row: u16| hit_arr(&geom, &view, (lanes.x + col, row));
    let clip_row = lanes.y;
    let id = view.tracks[0].clips[0].id;
    let last = view.tracks[0].clips[0].end_eighths / 8 - 1;
    let clip = |col: u16, part| Target::ArrClip {
        row: 0,
        id,
        part,
        tick: i64::from(col) * per_col,
    };
    assert_eq!(at(0, clip_row), Some(clip(0, ClipPart::Body)));
    assert_eq!(
        at(0, clip_row + 1),
        Some(clip(0, ClipPart::Body)),
        "preview row"
    );
    let end = u16::try_from(last).unwrap();
    assert_eq!(at(end, clip_row), Some(clip(end, ClipPart::End)));
    assert_eq!(at(end - 1, clip_row), Some(clip(end - 1, ClipPart::Body)));
    let empty = at(end + 1, clip_row);
    assert_eq!(
        empty,
        Some(Target::ArrCell {
            row: 0,
            tick: i64::from(end + 1) * per_col
        })
    );
    assert_eq!(
        at(3, clip_row - 1),
        Some(Target::ArrRuler { tick: 3 * per_col })
    );
    assert_eq!(
        hit_arr(&geom, &view, (geom.inner().x + 2, clip_row)),
        Some(Target::ArrHeader { row: 0 })
    );
    assert_eq!(
        hit_arr(&geom, &view, (geom.inner().x + 2, clip_row + 8)),
        None,
        "no such track"
    );
    assert_eq!(
        hit_arr(&geom, &view, (geom.inner().x + 2, clip_row - 1)),
        None,
        "ruler indent"
    );
    assert_eq!(hit_arr(&geom, &view, (0, clip_row)), None, "border");
}

#[test]
fn a_one_cell_clip_is_all_body_and_a_cut_clip_has_no_end() {
    let (body, mut view) = arr_view(100, 30);
    let geom = ArrGeom::new(body);
    let lanes = geom.lanes();
    let clip = &mut view.tracks[0].clips[0];
    (clip.start_eighths, clip.end_eighths) = (16, 24);
    let part = |view: &ArrangementView| match hit_arr(&geom, view, (lanes.x + 2, lanes.y)) {
        Some(Target::ArrClip { part, .. }) => part,
        other => panic!("{other:?}"),
    };
    assert_eq!(part(&view), ClipPart::Body);
    let clip = &mut view.tracks[0].clips[0];
    (clip.start_eighths, clip.end_eighths, clip.cut_right) = (16, 40, true);
    assert_eq!(
        hit_arr(&geom, &view, (lanes.x + 4, lanes.y)).map(|t| matches!(
            t,
            Target::ArrClip {
                part: ClipPart::Body,
                ..
            }
        )),
        Some(true)
    );
}

#[test]
fn loop_marker_cells_one_wide_loop_picks_start() {
    let (body, mut view) = arr_view(100, 30);
    let geom = ArrGeom::new(body);
    let lanes = geom.lanes();
    let ruler =
        |view: &ArrangementView, col: u16| hit_arr(&geom, view, (lanes.x + col, geom.inner().y));
    view.loop_cols = Some((5, 6));
    let markers = loop_marker_cols(&view);
    assert_eq!((markers.start, markers.end), (Some(5), None));
    assert_eq!(ruler(&view, 5), Some(Target::ArrLoopMarker(LoopEnd::Start)));
    view.loop_cols = Some((5, 9));
    assert_eq!(ruler(&view, 5), Some(Target::ArrLoopMarker(LoopEnd::Start)));
    assert_eq!(ruler(&view, 8), Some(Target::ArrLoopMarker(LoopEnd::End)));
    assert_eq!(
        ruler(&view, 9),
        Some(Target::ArrRuler {
            tick: 9 * view.ticks_per_col
        }),
        "the end is exclusive"
    );
    assert!(matches!(ruler(&view, 6), Some(Target::ArrRuler { .. })));
}

#[test]
fn loop_markers_off_screen_or_absent_are_not_hit() {
    let (_, mut view) = arr_view(100, 30);
    view.loop_cols = None;
    assert_eq!(
        loop_marker_cols(&view),
        crate::LoopMarkers::default(),
        "no loop, no markers"
    );
    let cols = i32::from(view.cols);
    view.loop_cols = Some((-3, cols + 4));
    assert_eq!(
        loop_marker_cols(&view),
        crate::LoopMarkers::default(),
        "both edges scrolled out"
    );
    view.loop_cols = Some((-3, 4));
    let markers = loop_marker_cols(&view);
    assert_eq!((markers.start, markers.end), (None, Some(3)));
}
