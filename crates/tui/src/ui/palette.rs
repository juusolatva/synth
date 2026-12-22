//! Colours shared by the screens.

use ratatui::style::Color;

/// The track palette: `Track.color & 7`. Light named colours, so the dark
/// label text on a coloured block reads in any theme.
pub(super) const PALETTE: [Color; 8] = [
    Color::Cyan,
    Color::Green,
    Color::Yellow,
    Color::Magenta,
    Color::LightBlue,
    Color::LightRed,
    Color::LightCyan,
    Color::LightGreen,
];
/// Text on a clip block or a strip name.
pub(super) const LABEL_FG: Color = Color::Black;

/// The palette colour of index `colour`.
pub(super) fn track_colour(colour: u8) -> Color {
    PALETTE[usize::from(colour & 7)]
}
