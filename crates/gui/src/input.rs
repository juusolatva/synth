//! egui events to app-core's keys and pointers.
//!
//! A printable key arrives as a `Key` event, which has its press and release,
//! and then a `Text` event, which has the character of the keyboard layout. The
//! two are put together here, and the character is remembered so that the
//! release names the same one.

use app_core::{
    Button, Key, KeyChord, KeyInput, KeyPhase, Modifiers, Pointer, PointerKind, Spot, Wheel,
};
use eframe::egui::{self, Event, MouseWheelUnit, PointerButton, Pos2, Vec2};

use crate::grid::Grid;

/// Points of a smooth scroll that make one notch of a wheel.
const NOTCH_POINTS: f32 = 40.0;
/// The most notches one event gives.
const MAX_NOTCHES: f32 = 20.0;

/// What one native event means to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Key(KeyInput),
    Pointer(Pointer),
    FocusLost,
}

/// A key event of egui, less what the app does not need.
#[derive(Debug, Clone, Copy)]
struct Stroke {
    key: egui::Key,
    /// Tells the keys of the keyboard apart, whatever the layout.
    id: egui::Key,
    pressed: bool,
    mods: Modifiers,
}

/// A button that went down or up.
#[derive(Debug, Clone, Copy)]
struct Click {
    button: Button,
    pressed: bool,
    mods: Modifiers,
}

/// A printable key that waits for its character.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    id: egui::Key,
    phase: KeyPhase,
}

/// The state between events.
#[derive(Debug, Default)]
pub struct Translator {
    /// The keys that are down, with what their press was.
    held: Vec<(egui::Key, KeyChord)>,
    waiting: Option<Waiting>,
    /// The character of the key just handled: its `Text` event says nothing new.
    handled: Option<char>,
    /// The button that is down and where it was last seen.
    drag: Option<(Button, Spot)>,
    /// Where the pointer is; wheel events do not say.
    pos: Pos2,
    /// Scrolling that does not make a notch yet.
    scrolled: Vec2,
}

impl Translator {
    /// What `event` means, in order.
    pub fn translate(&mut self, event: &Event, grid: &Grid) -> Vec<Input> {
        match event {
            Event::Key {
                key,
                physical_key,
                pressed,
                modifiers,
                ..
            } => {
                let stroke = Stroke {
                    key: *key,
                    id: physical_key.unwrap_or(*key),
                    pressed: *pressed,
                    mods: modifiers_of(*modifiers),
                };
                self.key(stroke).into_iter().collect()
            }
            Event::Text(text) => self.text(text),
            Event::WindowFocused(false) => {
                // The releases of the keys and the button go to another window.
                self.held.clear();
                self.waiting = None;
                let up = self.drag.take().map(|(button, spot)| {
                    pointer_at(PointerKind::Up(button), spot, Modifiers::default())
                });
                let up = up.map(Input::Pointer).into_iter();
                up.chain([Input::FocusLost]).collect()
            }
            _ => self.pointer(event, grid),
        }
    }

    fn key(&mut self, stroke: Stroke) -> Option<Input> {
        self.waiting = None;
        self.handled = None;
        let at = self.held.iter().position(|(id, _)| *id == stroke.id);
        if !stroke.pressed {
            let (_, chord) = self.held.swap_remove(at?);
            return Some(key_input(chord, KeyPhase::Release));
        }
        let phase = if at.is_some() {
            KeyPhase::Repeat
        } else {
            KeyPhase::Press
        };
        let Some(key) = plain_key(stroke) else {
            self.waiting = Some(Waiting {
                id: stroke.id,
                phase,
            });
            return None;
        };
        self.handled = match key {
            Key::Space => Some(' '),
            Key::Char(c) => Some(c),
            _ => None,
        };
        let chord = KeyChord::new(key, stroke.mods);
        self.hold(stroke.id, chord);
        Some(key_input(chord, phase))
    }

    /// Remembers what the key `id` was pressed as; a repeat keeps the first.
    fn hold(&mut self, id: egui::Key, chord: KeyChord) {
        if !self.held.iter().any(|(held, _)| *held == id) {
            self.held.push((id, chord));
        }
    }

    fn text(&mut self, text: &str) -> Vec<Input> {
        let handled = self.handled.take();
        // The text of a chord may be another character of the same key, as `>`
        // for Alt-Shift-`.`; that of a space is a space, or an accent that
        // waited for it.
        let own = match handled {
            Some(' ') => text == " ",
            handled => handled.is_some(),
        };
        if own {
            return Vec::new();
        }
        if let (Some(waiting), Some(c)) = (self.waiting.take(), only_char(text)) {
            let chord = KeyChord::char(c);
            self.hold(waiting.id, chord);
            return vec![key_input(chord, waiting.phase)];
        }
        // Composed text has no key that could be released later.
        text.chars()
            .flat_map(|c| [KeyPhase::Press, KeyPhase::Release].map(|p| (c, p)))
            .map(|(c, phase)| key_input(KeyChord::char(c), phase))
            .collect()
    }

    fn pointer(&mut self, event: &Event, grid: &Grid) -> Vec<Input> {
        match event {
            Event::PointerMoved(pos) => {
                self.pos = *pos;
                self.moved(grid).into_iter().collect()
            }
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } => {
                self.pos = *pos;
                let click = button_of(*button).map(|button| Click {
                    button,
                    pressed: *pressed,
                    mods: modifiers_of(*modifiers),
                });
                click
                    .and_then(|c| self.click(c, grid))
                    .into_iter()
                    .collect()
            }
            Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } => self.wheel(in_notches(*unit, *delta), grid, modifiers_of(*modifiers)),
            _ => Vec::new(),
        }
    }

    /// Where the pointer is.
    pub fn spot(&self, grid: &Grid) -> Spot {
        grid.spot_at(self.pos)
    }

    /// An event of the pointer where it is.
    fn at(&self, kind: PointerKind, grid: &Grid, mods: Modifiers) -> Input {
        Input::Pointer(pointer_at(kind, self.spot(grid), mods))
    }

    /// A drag, once per place it comes to.
    fn moved(&mut self, grid: &Grid) -> Option<Input> {
        let (button, last) = self.drag?;
        let spot = self.spot(grid);
        if spot == last {
            return None;
        }
        self.drag = Some((button, spot));
        Some(self.at(PointerKind::Drag(button), grid, Modifiers::default()))
    }

    fn click(&mut self, click: Click, grid: &Grid) -> Option<Input> {
        let button = click.button;
        if click.pressed {
            self.drag = Some((button, self.spot(grid)));
            return Some(self.at(PointerKind::Down(button), grid, click.mods));
        }
        // Not the button of the drag: its press was replaced by a later one.
        self.drag.take_if(|(down, ..)| *down == button)?;
        Some(self.at(PointerKind::Up(button), grid, click.mods))
    }

    fn wheel(&mut self, notches: Vec2, grid: &Grid, mods: Modifiers) -> Vec<Input> {
        self.scrolled += notches;
        let whole = vec2_trunc(self.scrolled);
        self.scrolled -= whole;
        let (up, left) = (whole.y > 0.0, whole.x > 0.0);
        let vertical = if up { Wheel::Up } else { Wheel::Down };
        let sideways = if left { Wheel::Left } else { Wheel::Right };
        [(whole.y, vertical), (whole.x, sideways)]
            .into_iter()
            .flat_map(|(count, wheel)| {
                let input = self.at(PointerKind::Wheel(wheel), grid, mods);
                std::iter::repeat_n(input, count.abs().min(MAX_NOTCHES) as usize)
            })
            .collect()
    }
}

fn pointer_at(kind: PointerKind, spot: Spot, mods: Modifiers) -> Pointer {
    Pointer {
        kind,
        col: spot.col,
        row: spot.row,
        mods,
        within: spot.within,
    }
}

fn vec2_trunc(v: Vec2) -> Vec2 {
    Vec2::new(v.x.trunc(), v.y.trunc())
}

fn key_input(chord: KeyChord, phase: KeyPhase) -> Input {
    Input::Key(KeyInput { chord, phase })
}

fn only_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

fn in_notches(unit: MouseWheelUnit, delta: Vec2) -> Vec2 {
    match unit {
        MouseWheelUnit::Point => delta / NOTCH_POINTS,
        MouseWheelUnit::Line | MouseWheelUnit::Page => delta,
    }
}

/// Middle and the side buttons have no gesture.
fn button_of(button: PointerButton) -> Option<Button> {
    match button {
        PointerButton::Primary => Some(Button::Left),
        PointerButton::Secondary => Some(Button::Right),
        _ => None,
    }
}

fn modifiers_of(mods: egui::Modifiers) -> Modifiers {
    Modifiers {
        ctrl: mods.ctrl,
        alt: mods.alt,
        shift: mods.shift,
    }
}

/// The key of a stroke that needs no `Text` event: a named key, or a character
/// with Ctrl or Alt, which may come without one.
fn plain_key(stroke: Stroke) -> Option<Key> {
    named_key(stroke.key).or_else(|| {
        let commanded = stroke.mods.ctrl || stroke.mods.alt;
        let c = match stroke.key {
            // egui's symbol for it is the mathematical sign.
            egui::Key::Minus => '-',
            key => only_char(key.symbol_or_name())?,
        };
        if !commanded {
            return None;
        }
        Some(Key::Char(if stroke.mods.shift {
            c
        } else {
            c.to_ascii_lowercase()
        }))
    })
}

fn named_key(key: egui::Key) -> Option<Key> {
    use egui::Key as K;
    Some(match key {
        K::Space => Key::Space,
        K::Enter => Key::Enter,
        K::Escape => Key::Esc,
        K::Tab => Key::Tab,
        K::Backspace => Key::Backspace,
        K::Delete => Key::Delete,
        K::ArrowLeft => Key::Left,
        K::ArrowRight => Key::Right,
        K::ArrowUp => Key::Up,
        K::ArrowDown => Key::Down,
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        _ => return function_key(key),
    })
}

/// `F1` to `F12`.
fn function_key(key: egui::Key) -> Option<Key> {
    let number = key.name().strip_prefix('F')?.parse().ok()?;
    (1..=12).contains(&number).then_some(Key::F(number))
}

#[cfg(test)]
mod tests;
