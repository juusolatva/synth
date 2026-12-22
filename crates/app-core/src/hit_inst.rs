//! Hit-test of the Instrument screen: a pure function of the geometry, the
//! view model the screen draws from and one absolute cell.

use crate::geom_inst::InstGeom;
use crate::hit::Target;
use crate::view::InstrumentView;

/// What the absolute cell is over, or `None` outside the list's rows, on a
/// section header and in the plots. A cell of the value bar is a
/// [`Target::ParamBar`], the rest of a parameter row a [`Target::ParamRow`].
#[must_use]
pub fn hit_inst(geom: &InstGeom, view: &InstrumentView, cell: (u16, u16)) -> Option<Target> {
    let (dy, dx) = geom.row_cell(cell.0, cell.1)?;
    let at = view.first + usize::from(dy);
    if view.rows.get(at)?.header {
        return None;
    }
    // Parameters are counted without the headers.
    let index = view.rows[..at].iter().filter(|r| !r.header).count();
    Some(match InstGeom::bar_cell(dx) {
        Some(cell) => Target::ParamBar { index, cell },
        None => Target::ParamRow { index },
    })
}
