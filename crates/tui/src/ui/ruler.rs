//! The bar and beat ruler shared by the time-based screens.

use app_core::{RulerKind, RulerMark};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// One ruler row: `indent` blank columns, then `cols` columns with the marks'
/// labels. Bar numbers go first; a beat number is left out when it would
/// touch another label.
pub fn line(marks: &[RulerMark], cols: u16, indent: u16) -> Line<'static> {
    let mut row = vec![' '; usize::from(cols)];
    let mut taken = vec![false; usize::from(cols) + 1];
    for kind in [RulerKind::Bar, RulerKind::Beat] {
        for mark in marks.iter().filter(|m| m.kind == kind) {
            place(&mut row, &mut taken, mark);
        }
    }
    Line::from(vec![
        Span::raw(" ".repeat(usize::from(indent))),
        Span::styled(
            row.into_iter().collect::<String>(),
            Style::new().fg(Color::DarkGray),
        ),
    ])
}

/// Writes the label at its column unless it or one blank column on
/// either side of it is taken.
fn place(row: &mut [char], taken: &mut [bool], mark: &RulerMark) {
    let start = usize::from(mark.col);
    let end = start + mark.label.chars().count();
    if end > row.len() || taken[start..=end.min(row.len())].iter().any(|t| *t) {
        return;
    }
    for (i, c) in mark.label.chars().enumerate() {
        row[start + i] = c;
    }
    taken[start..=end].fill(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(col: u16, kind: RulerKind, label: &str) -> RulerMark {
        RulerMark {
            col,
            kind,
            label: label.to_owned(),
        }
    }

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn labels_sit_at_their_columns_after_the_indent() {
        let marks = [
            mark(0, RulerKind::Bar, "1"),
            mark(8, RulerKind::Beat, "2"),
            mark(32, RulerKind::Bar, "10"),
        ];
        let out = text(&line(&marks, 40, 2));
        assert_eq!(&out[..4], "  1 ");
        assert_eq!(out.chars().nth(10), Some('2'));
        assert_eq!(&out[34..36], "10");
        assert_eq!(out.chars().count(), 42);
    }

    #[test]
    fn a_beat_that_touches_another_label_is_dropped_and_bars_win() {
        let marks = [
            mark(4, RulerKind::Beat, "2"),
            mark(5, RulerKind::Bar, "3"),
            mark(40, RulerKind::Bar, "99"),
        ];
        let out = text(&line(&marks, 41, 0));
        assert_eq!(out.chars().nth(5), Some('3'));
        assert_eq!(out.chars().nth(4), Some(' '), "the beat lost");
        assert!(out.ends_with(' '), "a label that does not fit is dropped");
    }

    #[test]
    fn a_beat_right_after_a_label_is_dropped_but_one_blank_column_is_enough() {
        let marks = [
            mark(0, RulerKind::Bar, "1"),
            mark(1, RulerKind::Beat, "2"),
            mark(3, RulerKind::Beat, "3"),
        ];
        let out = text(&line(&marks, 8, 0));
        assert_eq!(out, "1  3    ");
    }

    #[test]
    fn a_beat_right_before_a_label_is_dropped_but_one_blank_column_is_enough() {
        let marks = [
            mark(1, RulerKind::Beat, "2"),
            mark(2, RulerKind::Bar, "3"),
            mark(4, RulerKind::Beat, "4"),
        ];
        let out = text(&line(&marks, 8, 0));
        assert_eq!(out.chars().nth(1), Some(' '), "beat touching the label");
        assert_eq!(out.chars().nth(2), Some('3'));
    }
}
