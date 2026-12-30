//! The Mixer's pointer gestures against the rendered screen (M12b S3): the
//! cells the renderer draws a fader cap, a pan thumb and a name in are the
//! cells that select, set and drag.

use super::tests_pointer_common::{BODY_Y, Probe, Size, T100, T120, viewport_for};
use app_core::{App, Button, KeyChord, Modifiers, Pointer, PointerKind};
use ratatui::buffer::Buffer;

fn app_on_mixer(size: Size) -> App {
    let mut app = App::new();
    app.set_viewport(viewport_for(size));
    app.dispatch_key("4".parse::<KeyChord>().unwrap());
    app
}

/// Every cell of the buffer whose symbol is `symbol`, in reading order.
fn cells_with(buffer: &Buffer, symbol: &str) -> Vec<(u16, u16)> {
    let area = buffer.area;
    (area.y..area.bottom())
        .flat_map(|y| (area.x..area.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| buffer[(x, y)].symbol() == symbol)
        .collect()
}

fn click(app: &mut App, kind: PointerKind, (col, row): (u16, u16)) {
    let mods = Modifiers::default();
    app.dispatch_pointer(Pointer {
        kind,
        col,
        row,
        mods,
        within: None,
    });
}

/// Presses, drags to `to` and releases.
fn drag(app: &mut App, from: (u16, u16), to: (u16, u16)) {
    click(app, PointerKind::Down(Button::Left), from);
    click(app, PointerKind::Drag(Button::Left), to);
    click(app, PointerKind::Up(Button::Left), to);
}

#[test]
fn mixer_click_roundtrip_100x30_120x36() {
    for size in [T100, T120] {
        let mut app = app_on_mixer(size);
        let probe = Probe::new(&app, size);
        let track = app.view().mixer.unwrap().strips[0].id;
        let caps = cells_with(&probe.buffer, "\u{25c6}");
        assert_eq!(caps.len(), 2, "one track and the master");
        let layout = &probe.mixer().layout;
        let pan_y = BODY_Y + layout.origin.1 + layout.rows.pan;
        let thumbs: Vec<_> = cells_with(&probe.buffer, "\u{25cf}")
            .into_iter()
            .filter(|c| c.1 == pan_y)
            .collect();
        assert_eq!(thumbs.len(), 1, "the master has no pan thumb");
        let master_pan = probe.xy(None, u16::from(layout.pan_cols.0), layout.rows.pan);

        // The track's cap: pressing three rows above sets a higher level.
        drag(&mut app, caps[0], (caps[0].0, caps[0].1 - 3));
        let view = app.view().mixer.unwrap();
        assert_eq!(view.strips[0].id, track);
        assert!(view.strips[0].fader_db > 0.0, "{}x{}", size.w, size.h);
        // The master's cap: two rows below sets a lower level, on the master.
        drag(&mut app, caps[1], (caps[1].0, caps[1].1 + 2));
        let view = app.view().mixer.unwrap();
        assert!(view.master.fader_db < 0.0);
        assert_eq!(view.strips[0].fader_db, 6.0, "the track kept its level");
        // The track's thumb: the right end of the pan row.
        drag(&mut app, thumbs[0], (thumbs[0].0 + 5, thumbs[0].1));
        assert_eq!(app.view().mixer.unwrap().strips[0].pan, 1.0);
        // The master's pan row: refused.
        click(&mut app, PointerKind::Down(Button::Left), master_pan);
        click(&mut app, PointerKind::Up(Button::Left), master_pan);
        assert!(app.view().status.contains("master has no trim/pan"));
    }
}

#[test]
fn mixer_name_click_selects_the_strip_it_is_drawn_on() {
    for size in [T100, T120] {
        let mut app = app_on_mixer(size);
        app.dispatch_key("l".parse::<KeyChord>().unwrap());
        assert!(app.view().mixer.unwrap().master.selected);
        let probe = Probe::new(&app, size);
        let name = probe
            .rows()
            .iter()
            .enumerate()
            .find_map(|(y, row)| Some((row.find("Track 1")?, y)))
            .expect("the track's name is drawn");
        let at = (
            u16::try_from(name.0).unwrap(),
            u16::try_from(name.1).unwrap(),
        );
        click(&mut app, PointerKind::Down(Button::Left), at);
        click(&mut app, PointerKind::Up(Button::Left), at);
        assert!(app.view().mixer.unwrap().strips[0].selected);
    }
}
