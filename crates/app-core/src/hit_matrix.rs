//! Hit-test of the Mod page's table: a pure function of the geometry and one
//! absolute cell.

use project::ids::synth::{MOD_SLOTS, ModField};

use crate::geom_matrix::MatrixGeom;
use crate::hit::Target;
use crate::view::ModCell;

/// The cell of the table under the absolute cell, or the cell of an amount's
/// bar. `None` on the headings, between the cells and below the table.
pub(crate) fn hit_matrix(geom: &MatrixGeom, (col, row): (u16, u16)) -> Option<Target> {
    (0..MOD_SLOTS).find_map(|slot| {
        // The bar lies inside the amount's cell, so it is asked first.
        let bar = geom.bar(slot);
        if bar.contains(col, row) {
            let cell = u8::try_from(col - bar.x).ok()?;
            return Some(Target::ModBar { slot, cell });
        }
        ModField::ALL
            .into_iter()
            .map(|field| ModCell { slot, field })
            .find(|&cell| geom.cell(cell).contains(col, row))
            .map(|cell| Target::ModCell { cell })
    })
}
