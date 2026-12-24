//! The pointer over an open picker (PLAN.md 6.7): a click on an item chooses
//! it, one outside the box cancels, and the wheel moves the selection. Each
//! runs the action its key runs.

use crate::action::Action;
use crate::app::App;
use crate::geom_picker::PickerGeom;
use crate::pointer::{Button, Pointer, PointerKind, Wheel};

impl App {
    /// A pointer event while a picker is open. Drags, releases, the other
    /// buttons and a modified or sideways notch do nothing.
    pub(crate) fn picker_pointer(&mut self, pointer: Pointer) {
        let plain = !pointer.mods.ctrl && !pointer.mods.alt;
        match pointer.kind {
            PointerKind::Down(Button::Left) => self.picker_click(pointer),
            PointerKind::Wheel(Wheel::Up) if plain => self.dispatch(Action::PickerUp),
            PointerKind::Wheel(Wheel::Down) if plain => self.dispatch(Action::PickerDown),
            _ => {}
        }
    }

    fn picker_click(&mut self, pointer: Pointer) {
        if self.left_press(pointer).is_none() {
            return;
        }
        let area = self.ui.viewport.area;
        let Some(picker) = &mut self.ui.picker else {
            return;
        };
        let geom = PickerGeom::new(area, picker.items.len(), picker.selected);
        if let Some(item) = geom.item_at(pointer.col, pointer.row) {
            picker.selected = item;
            self.dispatch(Action::PickerConfirm);
        } else if !geom.rect.contains(pointer.col, pointer.row) {
            self.dispatch(Action::PickerCancel);
        }
        self.ui.click_switched = self.ui.picker.is_none();
    }

    /// Records a left press and tells whether it is a double click, or `None`
    /// when it is the second press of one whose first opened or closed a
    /// picker: it was not meant for what is under it now.
    pub(crate) fn left_press(&mut self, pointer: Pointer) -> Option<bool> {
        let switched = std::mem::take(&mut self.ui.click_switched);
        let double = self.note_click(pointer);
        (!(double && switched)).then_some(double)
    }
}
