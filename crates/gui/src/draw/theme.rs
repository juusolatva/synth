//! The colours.

use app_core::AutoMark;
use eframe::egui::Color32;

pub(super) const BACKGROUND: Color32 = Color32::from_rgb(24, 26, 31);
pub(super) const PANEL: Color32 = Color32::from_rgb(30, 33, 39);
pub(super) const BORDER: Color32 = Color32::from_rgb(62, 68, 81);
pub(super) const GRID_LINE: Color32 = Color32::from_rgb(48, 53, 63);
pub(super) const BAR: Color32 = Color32::from_rgb(44, 49, 60);
pub(super) const TAB: Color32 = Color32::from_rgb(58, 78, 112);
pub(super) const SELECTED_ROW: Color32 = Color32::from_rgb(38, 43, 53);
pub(super) const DIM: Color32 = Color32::from_rgb(120, 128, 143);
pub(super) const TEXT: Color32 = Color32::from_rgb(190, 196, 208);
pub(super) const BRIGHT: Color32 = Color32::from_rgb(240, 243, 248);
/// Text on a block of a track's colour.
pub(super) const LABEL: Color32 = Color32::from_rgb(20, 22, 26);
pub(super) const RED: Color32 = Color32::from_rgb(232, 92, 92);
pub(super) const YELLOW: Color32 = Color32::from_rgb(232, 200, 96);
pub(super) const GREEN: Color32 = Color32::from_rgb(112, 200, 120);
pub(super) const CYAN: Color32 = Color32::from_rgb(96, 196, 212);
pub(super) const MAGENTA: Color32 = Color32::from_rgb(208, 128, 216);
pub(super) const MUTED: Color32 = Color32::from_rgb(92, 98, 110);

pub(super) const WHITE_KEY: Color32 = Color32::from_rgb(206, 210, 218);
pub(super) const BLACK_KEY: Color32 = Color32::from_rgb(20, 22, 26);
/// The rows of the black keys.
pub(super) const BLACK_ROW: Color32 = Color32::from_rgb(25, 27, 33);
/// The softest and the loudest note.
const SOFT: Color32 = Color32::from_rgb(58, 86, 140);
const LOUD: Color32 = Color32::from_rgb(130, 232, 246);

/// Brighter for louder notes.
pub(super) fn velocity(velocity: u8) -> Color32 {
    SOFT.lerp_to_gamma(LOUD, f32::from(velocity.min(127)) / 127.0)
}

/// In the order of the terminal's palette.
const TRACKS: [Color32; 8] = [
    CYAN,
    GREEN,
    YELLOW,
    MAGENTA,
    Color32::from_rgb(116, 156, 240),
    Color32::from_rgb(240, 140, 128),
    Color32::from_rgb(150, 222, 226),
    Color32::from_rgb(170, 224, 150),
];

/// The colour of a track's palette index.
pub(super) fn track(colour: u8) -> Color32 {
    TRACKS[usize::from(colour) % TRACKS.len()]
}

/// The `A` of an automated parameter: dim while its lane is off.
pub(super) fn mark(mark: AutoMark) -> Color32 {
    match mark {
        AutoMark::On => YELLOW,
        AutoMark::Off => DIM,
    }
}
