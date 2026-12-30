//! The Mixer's picture against app-core's layout and hit-test.

use app_core::{CellPos, EditorGeom, MixerHit, MixerSlot, MixerView};

use super::*;

/// The demo song on the Mixer, with a second track, an EQ and its editor open.
fn mixer(cols: u16, rows: u16) -> (App, Grid) {
    let (mut app, grid) = demo(cols, rows);
    type_keys(&mut app, "T4");
    assert!(app.view().mixer.is_some());
    (app, grid)
}

/// What `hit` says about the point in the middle of `rect`.
fn hit(mixer: &MixerView, grid: &Grid, rect: Rect) -> (Option<MixerSlot>, MixerHit) {
    let cell = grid.cell_at(rect.center());
    let (x, y) = mixer.layout.absolute_origin(grid.areas().body);
    let at = CellPos::new(cell.x - x, cell.y - y);
    let found = mixer.layout.hit(at, mixer.strips.len()).expect("a hit");
    (found.slot, found.hit)
}

#[test]
fn names_and_pans_are_drawn_where_they_are_pressed() {
    for (cols, rows) in SIZES {
        let (app, grid) = mixer(cols, rows);
        let view = app.view();
        let mixer = view.mixer.as_ref().unwrap();
        let picture = Picture::of(&view, grid);
        for (i, strip) in mixer.strips.iter().enumerate() {
            let name = picture.find(&format!("{} {}", strip.label, strip.name));
            let start = Rect::from_min_size(name.min, grid.cell);
            let slot = Some(MixerSlot::Strip(i));
            assert_eq!(hit(mixer, &grid, start), (slot, MixerHit::Name));
        }
        let master = picture.find("M Master");
        let start = Rect::from_min_size(master.min, grid.cell);
        assert_eq!(
            hit(mixer, &grid, start),
            (Some(MixerSlot::Master), MixerHit::Name)
        );
    }
}

/// The caps are the blocks of their size, one per strip and the master last.
fn caps(picture: &Picture) -> Vec<Rect> {
    let mut caps = picture.blocks(theme::BRIGHT);
    caps.retain(|r| (r.width(), r.height()) == (18.0, 8.0));
    caps
}

#[test]
fn a_fader_cap_is_drawn_where_it_is_taken() {
    for (cols, rows) in SIZES {
        let (mut app, grid) = mixer(cols, rows);
        for _ in 0..12 {
            let view = app.view();
            let mixer = view.mixer.as_ref().unwrap();
            let caps = caps(&Picture::of(&view, grid));
            assert_eq!(caps.len(), mixer.strips.len() + 1);
            let selected = mixer.strips.iter().position(|s| s.selected).unwrap();
            let (slot, part) = hit(mixer, &grid, caps[selected]);
            let rows = mixer.layout.fader_rows();
            let fill = mixer.strips[selected].fader_fill;
            assert_eq!(slot, Some(MixerSlot::Strip(selected)));
            let MixerHit::Fader(row) = part else {
                panic!("{part:?}");
            };
            // On the boundary of two cells either may be the one drawn on.
            let cap = app_core::fader_cap_row(fill, rows);
            assert!(row.abs_diff(cap) <= 1, "{row} {cap} at {fill}");
            type_keys(&mut app, "jjj");
        }
    }
}

#[test]
fn a_meter_shows_its_bands_and_its_clip_light() {
    let (app, grid) = mixer(100, 30);
    let mut view = app.view();
    let meter = &mut view.mixer.as_mut().unwrap().strips[0].meter;
    let red = |picture: &Picture| picture.blocks(theme::RED).len();
    let full = u16::from(meter.rows) * 8;
    let yellow_from = meter.yellow_from;
    meter.fill_eighths = [full, yellow_from];
    let picture = Picture::of(&view, grid);
    let height = |rect: &Rect| (rect.height() / grid.cell.y * 8.0).round() as u16;
    let green: Vec<u16> = picture.blocks(theme::GREEN).iter().map(height).collect();
    // The strip's own blocks only: both channels are green up to yellow.
    let bands = green.iter().filter(|h| **h == yellow_from).count();
    assert_eq!(bands, 2);
    let before = red(&picture);
    view.mixer.as_mut().unwrap().strips[0].meter.clipped = true;
    assert_eq!(red(&Picture::of(&view, grid)), before + 2);
}

#[test]
fn the_effect_editor_draws_its_rows_where_they_are_pressed() {
    let (mut app, grid) = mixer(120, 36);
    app.dispatch(Action::MixerAdd);
    app.dispatch_key(KeyChord::plain(app_core::Key::Enter));
    app.dispatch(Action::MixerEdit);
    let view = app.view();
    let mixer = view.mixer.as_ref().unwrap();
    let editor = mixer.editor.as_ref().expect("the editor");
    let picture = Picture::of(&view, grid);
    let x = grid.areas().body.x + mixer.layout.origin.0 + mixer.layout.editor_x.unwrap();
    let height = mixer.layout.rows.meter_top + mixer.layout.rows.meter_rows;
    let panel = CellRect::new(
        x,
        grid.areas().body.y + 1,
        mixer.layout.editor_width,
        height,
    );
    let geom = EditorGeom::new(panel, editor);
    let mut seen = 0;
    for (text, rect, _) in picture.texts() {
        let cell = grid.cell_at(rect.left_center() + vec2(1.0, 0.0));
        let Some((index, 0)) = geom.row_cell((cell.x, cell.y)) else {
            continue;
        };
        assert_eq!(text, editor.rows[index].label);
        seen += 1;
    }
    assert_eq!(seen, geom.visible().len());
}
