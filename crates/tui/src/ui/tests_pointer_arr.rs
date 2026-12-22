//! The Arrangement's pointer gestures against the rendered screen (M12b S4):
//! the cells the renderer draws a clip label, a ruler bar mark and a clip's
//! last cell in are the cells that select, seek and drag.

use super::tests_pointer_common::{BODY_Y, Probe, Size, T100, T120, viewport_for};
use app_core::{App, Button, KeyChord, Modifiers, Pointer, PointerKind, Wheel};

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
