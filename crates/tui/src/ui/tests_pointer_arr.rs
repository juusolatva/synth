//! The Arrangement's pointer gestures against the rendered screen (M12b S4):
//! the cells the renderer draws a clip label, a ruler bar mark and a clip's
//! last cell in are the cells that select, seek and drag.

use super::tests_pointer_common::{BODY_Y, Probe, Size, T100, T120, viewport_for};
use app_core::{
    App, ArrGeom, Button, ClipPart, KeyChord, LoopEnd, Modifiers, Pointer, PointerKind, Target,
    Wheel, hit_arr,
};
use ratatui::style::Modifier;

fn app_on_arrangement(size: Size) -> App {
    let mut app = App::new();
    app.set_viewport(viewport_for(size));
    app.dispatch_key("1".parse::<KeyChord>().unwrap());
    app
}

fn send(app: &mut App, kind: PointerKind, (col, row): (u16, u16), mods: Modifiers) {
    app.dispatch_pointer(Pointer {
        kind,
        col,
        row,
        mods,
        within: None,
    });
}

fn click(app: &mut App, kind: PointerKind, at: (u16, u16)) {
    send(app, kind, at, Modifiers::default());
}

/// The column (in cells, not bytes) where `needle` starts in `row`.
fn char_col(row: &str, needle: &str) -> Option<usize> {
    let at = row.find(needle)?;
    Some(row[..at].chars().count())
}

/// Where `needle` starts in the rendered rows.
fn find_text(probe: &Probe, needle: &str) -> (u16, u16) {
    let found = probe
        .rows()
        .iter()
        .enumerate()
        .find_map(|(y, row)| Some((char_col(row, needle)?, y)));
    let (x, y) = found.unwrap_or_else(|| panic!("{needle} not drawn"));
    (u16::try_from(x).unwrap(), u16::try_from(y).unwrap())
}

#[test]
fn arr_click_roundtrip_100x30_120x36() {
    for size in [T100, T120] {
        let mut app = app_on_arrangement(size);
        let probe = Probe::new(&app, size);
        // The bar 2 mark on the ruler is where a click seeks to bar 2.
        let ruler_y = BODY_Y + 1;
        let ruler = &probe.rows()[usize::from(ruler_y)];
        let bar2 = char_col(ruler, "2").expect("bar 2 is marked");
        let bar2 = u16::try_from(bar2).unwrap();
        click(&mut app, PointerKind::Down(Button::Left), (bar2, ruler_y));
        click(&mut app, PointerKind::Up(Button::Left), (bar2, ruler_y));
        let view = app.view().arrangement.unwrap();
        assert_eq!(view.cursor_col, Some(32), "{}x{}", size.w, size.h);

        // The clip label is drawn on the clip: drag it one bar right.
        let label = find_text(&probe, "Pattern 1");
        click(&mut app, PointerKind::Down(Button::Left), label);
        let to = (label.0 + 32, label.1);
        click(&mut app, PointerKind::Drag(Button::Left), to);
        click(&mut app, PointerKind::Up(Button::Left), to);
        let after = Probe::new(&app, size);
        let moved = find_text(&after, "Pattern 1");
        assert_eq!(moved.0, label.0 + 32, "the clip moved a bar");
        app.dispatch_key("u".parse::<KeyChord>().unwrap());
        let restored = Probe::new(&app, size);
        assert_eq!(find_text(&restored, "Pattern 1"), label);
    }
}

#[test]
fn arr_wheel_scrolls_and_ctrl_wheel_zooms_the_rendered_ruler() {
    let mut app = app_on_arrangement(T100);
    let at = (40, 8);
    let before = Probe::new(&app, T100).rows();
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    send(&mut app, PointerKind::Wheel(Wheel::Down), at, alt);
    let scrolled = Probe::new(&app, T100).rows();
    assert_ne!(before[5], scrolled[5], "the ruler scrolled sideways");
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    send(&mut app, PointerKind::Wheel(Wheel::Up), at, ctrl);
    let zoomed = Probe::new(&app, T100).rows();
    assert_ne!(scrolled[5], zoomed[5], "the ruler zoomed");
}

fn press_keys(app: &mut App, keys: &[&str]) {
    for key in keys {
        app.dispatch_key(key.parse::<KeyChord>().unwrap());
    }
}

/// The hit-test of the cell `at`, against the app's own geometry and view.
fn hit_at(app: &App, size: Size, at: (u16, u16)) -> Option<Target> {
    let geom = ArrGeom::new(viewport_for(size).body);
    hit_arr(&geom, &app.view().arrangement.unwrap(), at)
}

/// Every glyph the renderer draws hits the target it stands for: a clip's
/// label (body), its last cell (the resize zone), a header name, the loop
/// markers, an empty lane cell, and nothing outside the drawn regions.
#[test]
fn arr_hit_roundtrip_100x30_120x36() {
    for size in [T100, T120] {
        let tag = format!("{}x{}", size.w, size.h);
        let mut app = app_on_arrangement(size);
        // A loop over bars 2 to 3: `]` then `[` set its edges at the cursor.
        press_keys(&mut app, &["Z", "Z", "l", "[", "l", "]"]);
        let probe = Probe::new(&app, size);
        let rows = probe.rows();

        // The label cell is the clip body; its last cell is the resize zone.
        let (lx, ly) = find_text(&probe, "Pattern 1");
        let body = |x: u16| probe.buffer[(x, ly)].bg;
        let mut last = lx;
        while body(last + 1) == body(lx) {
            last += 1;
        }
        let Some(Target::ArrClip { part, row: 0, .. }) = hit_at(&app, size, (lx, ly)) else {
            panic!("{tag}: the label is not a clip");
        };
        assert_eq!(part, ClipPart::Body, "{tag}");
        let Some(Target::ArrClip { part, .. }) = hit_at(&app, size, (last, ly)) else {
            panic!("{tag}: the last clip cell is not a clip");
        };
        assert_eq!(part, ClipPart::End, "{tag}: the clip's last glyph cell");
        assert!(last > lx + 8, "{tag}: the clip spans columns");

        // The header's name cell selects its track.
        let name = &app.view().arrangement.unwrap().tracks[0].name;
        let (hx, hy) = find_text(&probe, name);
        assert_eq!(
            hit_at(&app, size, (hx, hy)),
            Some(Target::ArrHeader { row: 0 }),
            "{tag}"
        );

        // The loop edges are the bold underlined cells of the ruler row.
        let ruler_y = ArrGeom::new(viewport_for(size).body).ruler_row().y;
        let marked: Vec<u16> = (0..size.w)
            .filter(|x| {
                let m = probe.buffer[(*x, ruler_y)].modifier;
                m.contains(Modifier::BOLD | Modifier::UNDERLINED)
            })
            .collect();
        assert_eq!(marked.len(), 2, "{tag}: two loop edges drawn; {rows:?}");
        assert_eq!(
            hit_at(&app, size, (marked[0], ruler_y)),
            Some(Target::ArrLoopMarker(LoopEnd::Start)),
            "{tag}"
        );
        assert_eq!(
            hit_at(&app, size, (marked[1], ruler_y)),
            Some(Target::ArrLoopMarker(LoopEnd::End)),
            "{tag}"
        );

        // An empty lane cell right of the clip, and cells outside the body.
        let empty = (last + 3, ly);
        assert!(
            matches!(
                hit_at(&app, size, empty),
                Some(Target::ArrCell { row: 0, .. })
            ),
            "{tag}"
        );
        assert_eq!(
            hit_at(&app, size, (0, 0)),
            None,
            "{tag}: the transport is not the Arrangement"
        );
        assert_eq!(
            hit_at(&app, size, (0, size.h - 1)),
            None,
            "{tag}: the status row"
        );
    }
}
