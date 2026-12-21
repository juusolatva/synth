//! The velocity lane under the piano roll: one column of eighth-block bars per
//! roll column, the loudest note start of the column. It draws `LaneView`.

use app_core::LaneView;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Bar glyphs by filled eighths of a cell, 0 to 8.
const EIGHTHS: [&str; 9] = [
    " ", "\u{2581}", "\u{2582}", "\u{2583}", "\u{2584}", "\u{2585}", "\u{2586}", "\u{2587}",
    "\u{2588}",
];
/// The separator line between the roll and the lane.
const RULE: &str = "\u{2500}";

/// Foreground of the bars.
const BAR: Color = Color::Cyan;
/// Foreground of the bar of the note under the cursor.
const SELECTED_BAR: Color = Color::Yellow;

/// Rows the lane needs below the roll: its separator and its bars.
#[must_use]
pub fn height(lane: &LaneView) -> u16 {
    if lane.rows == 0 {
        0
    } else {
        1 + u16::from(lane.rows)
    }
}

/// The glyph of the bar `eighths` high in the lane row `row_from_bottom`
/// (0 is the lowest row).
fn glyph(eighths: u8, row_from_bottom: u8) -> &'static str {
    let filled = i32::from(eighths) - 8 * i32::from(row_from_bottom);
    EIGHTHS[usize::try_from(filled.clamp(0, 8)).unwrap_or(0)]
}

/// Draws the separator and the bars into `area`, `key_width` cells right of
/// its left edge (under the piano keys) and `cols` columns wide.
pub fn draw(frame: &mut Frame, area: Rect, lane: &LaneView, geometry: (u16, u16)) {
    let (key_width, cols) = geometry;
    if area.height == 0 || lane.rows == 0 {
        return;
    }
    let label_style = if lane.focused {
        Style::new()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    let key = usize::from(key_width);
    let label = format!("{:<key$}", " vel");
    let mut lines = vec![Line::from(vec![
        Span::styled(label.chars().take(key).collect::<String>(), label_style),
        Span::styled(RULE.repeat(usize::from(cols)), label_style),
    ])];
    for row in (0..lane.rows).rev() {
        let mut spans = vec![Span::raw(" ".repeat(key))];
        spans.extend((0..cols).map(|col| {
            let eighths = lane.bars.get(usize::from(col)).copied().unwrap_or(0);
            let color = if lane.selected_col == Some(col) {
                SELECTED_BAR
            } else {
                BAR
            };
            Span::styled(glyph(eighths, row), Style::new().fg(color))
        }));
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_fills_rows_from_the_bottom() {
        // 12 eighths: the lower row is full, the next is half full.
        assert_eq!(glyph(12, 0), "\u{2588}");
        assert_eq!(glyph(12, 1), "\u{2584}");
        assert_eq!(glyph(12, 2), " ");
        assert_eq!(glyph(0, 0), " ");
        assert_eq!(glyph(1, 0), "\u{2581}");
    }

    #[test]
    fn the_lane_height_counts_the_separator() {
        let lane = |rows| LaneView {
            rows,
            ..LaneView::default()
        };
        assert_eq!((height(&lane(0)), height(&lane(3))), (0, 4));
    }
}
