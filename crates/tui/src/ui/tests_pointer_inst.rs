//! The Instrument's pointer hit-test against the rendered screen (M12b S7):
//! the cells the renderer draws a value bar and a parameter name in are the
//! cells that hit them, and headers, the border and the plots hit nothing.

use super::tests_pointer_common::{Probe, Size, T100, T120, viewport_for};
use app_core::{Action, App, BAR_CELLS, InstGeom, InstrumentView, KeyChord, Target, hit_inst};

const BAR_LIT: &str = "\u{2588}";
const BAR_DIM: &str = "\u{2591}";
const HEADER_RULE: &str = "\u{2500}";

/// The Instrument screen with the selection moved to the row `label`, so a
/// 100x30 window (22 rows) shows rows past the first screenful.
fn inst_app(size: Size, label: &str) -> App {
    let mut app = App::new();
    app.set_viewport(viewport_for(size));
    app.dispatch(Action::ScreenInstrument);
    // Once for each row of the list, headers included.
    let rows = app
        .view()
        .instrument
        .expect("the Instrument screen")
        .rows
        .len();
    for _ in 0..rows {
        let v = app.view().instrument.expect("the Instrument screen");
        if v.rows[v.selected].label == label {
            return app;
        }
        app.dispatch_key("j".parse::<KeyChord>().unwrap());
    }
    panic!("no row {label}");
}

fn hit_at(app: &App, size: Size, at: (u16, u16)) -> Option<Target> {
    let geom = InstGeom::new(viewport_for(size).body);
    let view: InstrumentView = app.view().instrument.unwrap();
    hit_inst(&geom, &view, at)
}

/// Every drawn bar cell hits its bar at its own cell; a row's eight cells
/// are consecutive.
fn check_bars(app: &App, probe: &Probe, size: Size, tag: &str) {
    let inner = InstGeom::new(viewport_for(size).body).inner();
    let mut bar_rows = 0;
    for y in inner.y..inner.y + inner.h {
        let cells: Vec<u16> = (inner.x..inner.x + inner.w)
            .filter(|&x| matches!(probe.buffer[(x, y)].symbol(), BAR_LIT | BAR_DIM))
            .collect();
        if cells.is_empty() {
            continue;
        }
        bar_rows += 1;
        assert_eq!(cells.len(), BAR_CELLS, "{tag}: row {y}");
        for (i, &x) in cells.iter().enumerate() {
            let Some(Target::ParamBar { cell, .. }) = hit_at(app, size, (x, y)) else {
                panic!("{tag}: bar glyph at {x},{y} is not a bar");
            };
            assert_eq!(usize::from(cell), i, "{tag}: {x},{y}");
        }
    }
    assert!(bar_rows > 10, "{tag}: the list shows many parameters");
}

/// A cell of the list hits a row exactly where a parameter's name starts the
/// row; header rules, blank rows, the border and the plots hit nothing.
fn check_rows(app: &App, probe: &Probe, size: Size, tag: &str) {
    let geom = InstGeom::new(viewport_for(size).body);
    let inner = geom.inner();
    for y in inner.y..inner.y + inner.h {
        let first = probe.buffer[(inner.x, y)].symbol();
        let is_param = first != " " && first != HEADER_RULE;
        for x in inner.x..inner.x + inner.w {
            assert_eq!(
                hit_at(app, size, (x, y)).is_some(),
                is_param,
                "{tag}: {x},{y}"
            );
        }
    }
    let list = geom.list();
    for at in [(list.x, inner.y), (list.x + list.w - 1, inner.y + 1)] {
        assert_eq!(hit_at(app, size, at), None, "{tag}: border {at:?}");
    }
    let plots = geom.plots();
    assert_eq!(hit_at(app, size, (plots.x + 2, plots.y + 3)), None, "{tag}");
    assert_eq!(hit_at(app, size, (0, 0)), None, "{tag}: the transport");
}

/// The selected row's name is drawn on the cell that hits its parameter.
fn check_selected_row(app: &App, probe: &Probe, size: Size, tag: &str) {
    let view = app.view().instrument.unwrap();
    let inner = InstGeom::new(viewport_for(size).body).inner();
    let y = inner.y + u16::try_from(view.selected - view.first).unwrap();
    assert!(probe.rows()[usize::from(y)].contains(&view.rows[view.selected].label));
    let params = view.rows[..view.selected]
        .iter()
        .filter(|r| !r.header)
        .count();
    assert_eq!(
        hit_at(app, size, (inner.x + 1, y)),
        Some(Target::ParamRow { index: params }),
        "{tag}"
    );
}

#[test]
fn inst_hit_roundtrip_100x30_120x36() {
    for size in [T100, T120] {
        let tag = format!("{}x{}", size.w, size.h);
        let app = inst_app(size, "Cutoff");
        let probe = Probe::new(&app, size);
        check_bars(&app, &probe, size, &tag);
        check_rows(&app, &probe, size, &tag);
        check_selected_row(&app, &probe, size, &tag);
    }
}
