//! The Mixer's picture against app-core's layout and hit-test.

use app_core::{
    Button, CellPos, EditorGeom, MixerHit, MixerSlot, MixerView, Modifiers, Pointer, PointerKind,
};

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
fn names_are_drawn_where_they_are_pressed() {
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

/// Every corner of `mark`, a little inside it, takes `strip`'s fader or pan
/// without changing it, and the pointer drags it from there.
fn all_take(app: &mut App, grid: &Grid, mark: Rect, drag: Vec2) {
    let levels = |app: &App| {
        let (_, strip) = selected(app.view().mixer.as_ref().unwrap());
        (strip.fader_db, strip.pan)
    };
    let before = levels(app);
    let mark = mark.shrink(0.1);
    for corner in [mark.left_top(), mark.right_top(), mark.left_bottom()] {
        mouse(app, grid, PointerKind::Down(Button::Left), corner);
        assert_eq!(levels(app), before, "a press at {corner}");
        mouse(app, grid, PointerKind::Drag(Button::Left), corner + drag);
        assert_ne!(levels(app), before, "a drag from {corner}");
        mouse(app, grid, PointerKind::Drag(Button::Left), corner);
        assert_eq!(levels(app), before, "back at {corner}");
        mouse(app, grid, PointerKind::Up(Button::Left), corner);
    }
}

fn mouse(app: &mut App, grid: &Grid, kind: PointerKind, at: Pos2) {
    let spot = grid.spot_at(at);
    app.dispatch_pointer(Pointer {
        kind,
        col: spot.col,
        row: spot.row,
        mods: Modifiers::default(),
        within: spot.within,
    });
    app.tick(0);
}

/// The strip under the cursor and its index.
fn selected(mixer: &MixerView) -> (usize, app_core::StripView) {
    let found = mixer.strips.iter().enumerate().find(|(_, s)| s.selected);
    let (at, strip) = found.expect("a selected strip");
    (at, strip.clone())
}

/// The caps are the blocks of their size, one per strip and the master last.
fn caps(picture: &Picture, grid: &Grid) -> Vec<Rect> {
    let size = vec2(grid.cell.x, strip::CAP);
    let mut caps = picture.blocks(theme::BRIGHT);
    caps.retain(|r| (r.size() - size).length() < 0.1);
    caps
}

#[test]
fn a_fader_cap_is_drawn_where_it_is_taken() {
    // The first height has its 0 dB on the boundary of two rows.
    for (cols, rows) in SIZES {
        let (mut app, grid) = mixer(cols, rows);
        for _ in 0..30 {
            let view = app.view();
            let mixer = view.mixer.as_ref().unwrap();
            let caps = caps(&Picture::of(&view, grid), &grid);
            assert_eq!(caps.len(), mixer.strips.len() + 1);
            let (at, strip) = selected(mixer);
            // Away from the end of the scale it may be at.
            let way = if strip.fader_fill > 0.5 { 12.0 } else { -12.0 };
            all_take(&mut app, &grid, caps[at], vec2(0.0, way));
            type_keys(&mut app, "j");
        }
    }
}

#[test]
fn a_pan_thumb_is_drawn_where_it_is_taken() {
    let (mut app, grid) = mixer(100, 30);
    type_keys(&mut app, &"H".repeat(30));
    let mut last = f32::MIN;
    for _ in 0..60 {
        let view = app.view();
        let mixer = view.mixer.as_ref().unwrap();
        let thumbs = Picture::of(&view, grid).discs(theme::BRIGHT);
        assert_eq!(thumbs.len(), mixer.strips.len());
        let (at, strip) = selected(mixer);
        // It is where the pan is, not in the middle of the nearest cell.
        let x = thumbs[at].center().x;
        assert!(x > last || strip.pan >= 1.0, "{x} after {last}");
        last = x;
        let way = if strip.pan > 0.0 { -8.0 } else { 8.0 };
        all_take(&mut app, &grid, thumbs[at], vec2(way, 0.0));
        type_keys(&mut app, "L");
    }
}

/// The cell at a place of the first strip.
fn cell_of(mixer: &MixerView, grid: &Grid, col: u16, row: u16) -> Rect {
    let (x, y) = mixer.layout.absolute_origin(grid.areas().body);
    grid.rect(CellRect::new(x + col, y + row, 1, 1))
}

#[test]
fn the_marks_of_a_fader_and_a_pan_do_not_meet() {
    let (app, grid) = mixer(100, 30);
    let mut view = app.view();
    let strip = &mut view.mixer.as_mut().unwrap().strips[0];
    strip.fader_text = "-12.0".to_owned();
    strip.pan_text = "R100".to_owned();
    strip.fader_mark = Some(app_core::AutoMark::On);
    strip.pan_mark = Some(app_core::AutoMark::Off);
    let picture = Picture::of(&view, grid);
    let mixer = view.mixer.as_ref().unwrap();
    let ink = |col| picture.ink("A", cell_of(mixer, &grid, col, mixer.layout.rows.db));
    assert_eq!(ink(5), Some(theme::mark(app_core::AutoMark::On)));
    assert_eq!(ink(6), Some(theme::mark(app_core::AutoMark::Off)));
}

#[test]
fn a_solo_that_does_nothing_is_dim() {
    let (app, grid) = mixer(100, 30);
    let mut view = app.view();
    view.mixer.as_mut().unwrap().strips[1].solo_disabled = true;
    let picture = Picture::of(&view, grid);
    let mixer = view.mixer.as_ref().unwrap();
    let col = u16::from(mixer.layout.flag_cells.solo);
    let row = mixer.layout.rows.flags;
    let ink = |col| picture.ink("S", cell_of(mixer, &grid, col, row));
    assert_eq!(ink(col), Some(theme::TEXT));
    assert_eq!(ink(col + mixer.layout.strip_pitch), Some(theme::DIM));
}

#[test]
fn inserts_sends_and_gain_reduction_are_drawn_in_their_rows() {
    let (app, grid) = mixer(100, 30);
    let mut view = app.view();
    let rows = view.mixer.as_ref().unwrap().layout.rows;
    let strip = &mut view.mixer.as_mut().unwrap().strips[0];
    strip.inserts = vec![app_core::InsertSlotView {
        kind_label: "CP",
        bypassed: true,
        selected: false,
        key: Some("Kick".to_owned()),
        listen: false,
    }];
    strip.sends = vec![app_core::SendView {
        name: "Rev".to_owned(),
        level_text: " -12".to_owned(),
        fill: 0.5,
        pre: false,
        selected: false,
        mark: None,
    }];
    strip.meter.gr_eighths = 12;
    let picture = Picture::of(&view, grid);
    let mixer = view.mixer.as_ref().unwrap();
    let at = |col, row| cell_of(mixer, &grid, col, row);
    let insert = picture.ink("[CP]<Kick", at(0, rows.insert_first));
    assert_eq!(insert, Some(theme::DIM));
    let empty = picture.ink("\u{b7}", at(0, rows.insert_first + 1));
    assert_eq!(empty, Some(theme::DIM));
    assert!(picture.ink("Rev", at(0, rows.send_first)).is_some());
    assert!(picture.ink(" -12", at(3, rows.send_first)).is_some());
    let in_cell = |colour, cell: Rect| {
        let blocks = picture.blocks(colour);
        blocks.into_iter().find(|b| cell.contains(b.min))
    };
    let bar = in_cell(theme::CYAN, at(7, rows.send_first)).expect("the send's bar");
    let room = f32::from(mixer.layout.strip_width - 7) * grid.cell.x;
    assert!((bar.width() - room / 2.0).abs() < 0.1);
    let gr = at(u16::from(mixer.layout.gr_col), rows.meter_top + 1);
    let gr = in_cell(theme::RED, gr).expect("the gain reduction");
    assert!((gr.height() - 1.5 * grid.cell.y).abs() < 0.1);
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

/// The view with an effect in the editor.
fn with_editor() -> (ViewSnapshot, Grid) {
    let (mut app, grid) = mixer(120, 36);
    app.dispatch(Action::MixerAdd);
    app.dispatch_key(KeyChord::plain(app_core::Key::Enter));
    app.dispatch(Action::MixerEdit);
    (app.view(), grid)
}

fn editor_geom(view: &ViewSnapshot, grid: &Grid) -> EditorGeom {
    let mixer = view.mixer.as_ref().unwrap();
    let body = grid.areas().body;
    let panel = CellRect::new(
        body.x + mixer.layout.origin.0 + mixer.layout.editor_x.unwrap(),
        body.y + 1,
        mixer.layout.editor_width,
        mixer.layout.rows.meter_top + mixer.layout.rows.meter_rows,
    );
    EditorGeom::new(panel, mixer.editor.as_ref().expect("the editor"))
}

/// Each parameter in view is on the row that takes its clicks, with a bar, and
/// the selected one is lit.
#[track_caller]
fn assert_editor_rows(view: &ViewSnapshot, grid: &Grid) {
    let editor = view.mixer.as_ref().unwrap().editor.as_ref().unwrap();
    let geom = editor_geom(view, grid);
    let picture = Picture::of(view, *grid);
    let lit = picture.blocks(theme::TAB);
    let mut seen = 0;
    for (text, rect, _) in picture.texts() {
        let cell = grid.cell_at(rect.left_center() + vec2(1.0, 0.0));
        let Some((index, 0)) = geom.row_cell((cell.x, cell.y)) else {
            continue;
        };
        assert_eq!(text, editor.rows[index].label);
        let is_lit = lit.iter().any(|b| b.contains(rect.center()));
        assert_eq!(is_lit, index == editor.selected, "{text}");
        seen += 1;
    }
    assert_eq!(seen, geom.visible().len());
    let bars = picture.blocks(theme::CYAN);
    assert_eq!(bars.len(), geom.visible().len(), "a bar in every row");
}

#[test]
fn the_effect_editor_draws_its_rows_where_they_are_pressed() {
    let (mut view, grid) = with_editor();
    assert_editor_rows(&view, &grid);

    // More rows than there is room for, below the line of a sidechain key.
    let editor = view.mixer.as_mut().unwrap().editor.as_mut().unwrap();
    let row = editor.rows[0].clone();
    editor.rows = (0..80).map(|_| row.clone()).collect();
    for (i, row) in editor.rows.iter_mut().enumerate() {
        row.label = format!("Row {i}");
    }
    editor.selected = 60;
    editor.key = Some("Kick post".to_owned());
    assert_editor_rows(&view, &grid);
    let geom = editor_geom(&view, &grid);
    assert!(geom.visible().start > 0);
    let picture = Picture::of(&view, grid);
    let inner = geom.panel().inner();
    let key = grid.cell_at(picture.find("key: Kick post").left_center() + vec2(1.0, 0.0));
    assert_eq!((key.x, key.y), (inner.x, inner.y));
}

#[test]
fn the_effect_editor_says_that_its_effect_is_bypassed() {
    let (mut view, grid) = with_editor();
    assert!(!Picture::of(&view, grid).shows("[bypassed]"));
    let editor = view.mixer.as_mut().unwrap().editor.as_mut().unwrap();
    editor.bypassed = true;
    assert!(Picture::of(&view, grid).shows("[bypassed]"));
}
