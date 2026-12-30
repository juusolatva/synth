//! The Instrument screen: what is drawn lies where the hit-test has it, on
//! every page.

use app_core::{
    AutoMark, ChannelRow, ChannelRowView, Curve, EditorGeom, InstGeom, InstPage, InstrumentView,
    MatrixGeom, ModCell, ModField, RowPart, Target, hit_inst,
};

use super::pattern::drums;
use super::*;

/// What a test looks at: a view, its picture and where things are.
struct Shown {
    inst: InstrumentView,
    picture: Picture,
    grid: Grid,
}

impl Shown {
    fn of(app: &App, grid: Grid) -> Self {
        Self::changed(app, grid, |_| {})
    }

    /// The picture of a view that `change` made different from the app's.
    fn changed(app: &App, grid: Grid, change: impl FnOnce(&mut InstrumentView)) -> Self {
        let mut view = app.view();
        change(view.instrument.as_mut().expect("the Instrument screen"));
        let picture = Picture::of(&view, grid);
        let inst = view.instrument.unwrap();
        Self {
            inst,
            picture,
            grid,
        }
    }

    fn geom(&self) -> InstGeom {
        InstGeom::new(self.grid.areas().body)
    }

    fn matrix(&self) -> MatrixGeom {
        self.geom().matrix()
    }

    fn editor(&self) -> EditorGeom {
        self.geom().editor(self.inst.editor.as_ref().unwrap())
    }

    /// What a press at `pos` is on.
    fn hit(&self, pos: Pos2) -> Option<Target> {
        let cell = self.grid.cell_at(pos);
        hit_inst(&self.geom(), &self.inst, (cell.x, cell.y))
    }

    /// What a press on the text `wanted`, drawn on `line`, is on.
    #[track_caller]
    fn hit_text(&self, wanted: &str, line: CellRect) -> Option<Target> {
        let line = self.grid.rect(line);
        let texts = self.picture.texts();
        let on_line = |rect: &Rect| line.y_range().contains(rect.center().y);
        let found = texts
            .iter()
            .find(|(text, rect, _)| text.trim() == wanted && on_line(rect));
        let (text, rect, _) = found.unwrap_or_else(|| panic!("no {wanted:?} in {texts:?}"));
        // Of a value padded on the left, the last character.
        let padded = text.starts_with(' ');
        let x = if padded { rect.right() } else { rect.left() };
        let inward = if padded { -2.0 } else { 2.0 };
        self.hit(pos2(x + inward, rect.center().y))
    }

    /// The troughs of the bars, from the top down.
    fn bars(&self) -> Vec<Rect> {
        let mut bars = self.picture.blocks(theme::GRID_LINE);
        bars.sort_by(|a, b| a.top().total_cmp(&b.top()));
        bars
    }

    /// The line `dy` of the list.
    fn line(&self, dy: usize) -> CellRect {
        let inner = self.geom().inner();
        CellRect::new(inner.x, inner.y + dy as u16, inner.w, 1)
    }

    fn lit(&self, cells: CellRect) -> bool {
        let rect = self.grid.rect(cells);
        self.picture.blocks(theme::TAB).contains(&rect)
    }
}

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        app.dispatch_key(chord.parse().unwrap());
    }
}

/// The demo song's sound after `chords` on the Instrument screen.
fn synth(size: (u16, u16), chords: &str) -> (App, Grid) {
    let (mut app, grid) = demo(size.0, size.1);
    app.dispatch(Action::ScreenInstrument);
    keys(&mut app, chords);
    (app, grid)
}

/// A snare on its Channel page, with a compressor, a bypassed EQ and a send.
fn full_snare(size: (u16, u16)) -> (App, Grid) {
    let grid = grid_of(size.0, size.1);
    let mut app = drums(grid);
    app.dispatch(Action::ScreenInstrument);
    keys(&mut app, "J J J J K f i j j enter i enter b R S enter m");
    (app, grid)
}

/// A press anywhere on the trough `bar` is on a bar, and beside it is not.
#[track_caller]
fn assert_bar(shown: &Shown, bar: Rect, is_bar: impl Fn(Target) -> bool) {
    for x in [bar.left() + 1.0, bar.center().x, bar.right() - 1.0] {
        let hit = shown.hit(pos2(x, bar.center().y));
        assert!(hit.is_some_and(&is_bar), "{hit:?} at {bar:?}");
    }
    for x in [bar.left() - 1.0, bar.right() + 1.0] {
        let hit = shown.hit(pos2(x, bar.center().y));
        assert!(!hit.is_some_and(&is_bar), "{hit:?} beside {bar:?}");
    }
}

#[test]
fn the_page_names_are_drawn_where_they_are_pressed() {
    for size in SIZES {
        for (chords, shown_page) in [
            ("", InstPage::Sound),
            ("m", InstPage::Mod),
            ("f", InstPage::Channel),
        ] {
            let (app, grid) = synth(size, chords);
            let shown = Shown::of(&app, grid);
            let border = shown.geom().page_name(InstPage::Sound);
            let names = [
                ("Sound", InstPage::Sound),
                ("Mod", InstPage::Mod),
                ("Channel", InstPage::Channel),
            ];
            for (name, page) in names {
                let hit = shown.hit_text(name, border);
                assert_eq!(hit, Some(Target::PageName { page }));
                assert_eq!(shown.lit(shown.geom().page_name(page)), page == shown_page);
            }
        }
    }
}

#[test]
fn a_changed_channel_has_a_star() {
    let (app, grid) = synth(SIZES[0], "f i enter");
    assert!(Shown::of(&app, grid).picture.shows("Channel*"));
}

#[test]
fn every_parameter_is_drawn_where_it_is_pressed() {
    for size in SIZES {
        // The list is scrolled, and has headings above and in view.
        let (app, grid) = synth(size, &"j ".repeat(40));
        let shown = Shown::of(&app, grid);
        let inst = &shown.inst;
        assert!(inst.first > 0);
        let visible = usize::from(shown.geom().rows());
        let rows = inst.rows.iter().enumerate().skip(inst.first).take(visible);
        let mut parameters = 0;
        for (dy, (at, row)) in rows.enumerate() {
            let line = shown.line(dy);
            let hit = shown.hit_text(&row.label, line);
            assert_eq!(shown.lit(line), at == inst.selected, "{}", row.label);
            if row.header {
                assert_eq!(hit, None, "{}", row.label);
                continue;
            }
            parameters += 1;
            let index = inst.rows[..at].iter().filter(|r| !r.header).count();
            assert_eq!(hit, Some(Target::ParamRow { index }));
            let hit = shown.hit_text(row.value_text.trim(), line);
            assert_eq!(hit, Some(Target::ParamRow { index }), "{}", row.value_text);
        }
        assert_eq!(shown.bars().len(), parameters);
        for bar in shown.bars() {
            assert_bar(&shown, bar, |t| matches!(t, Target::ParamBar { .. }));
        }
    }
}

#[test]
fn a_changed_parameter_is_brighter() {
    let (app, grid) = synth(SIZES[0], "");
    let shown = Shown::changed(&app, grid, |inst| {
        inst.rows[2].is_default = true;
        inst.rows[3].is_default = false;
    });
    for (dy, colour) in [(2, theme::TEXT), (3, theme::BRIGHT)] {
        let label = &shown.inst.rows[dy].label;
        let ink = shown.picture.ink(label, grid.rect(shown.line(dy)));
        assert_eq!(ink, Some(colour), "{label}");
    }
}

#[test]
fn a_bar_is_lit_as_far_as_its_value() {
    let (app, grid) = synth(SIZES[0], "");
    let shown = Shown::changed(&app, grid, |inst| {
        let fills = [0.0, 0.25, 1.0];
        let rows = inst.rows.iter_mut().filter(|r| !r.header);
        for (row, fill) in rows.zip(fills) {
            row.fill = fill;
        }
    });
    let mut lit = shown.picture.blocks(theme::CYAN);
    lit.sort_by(|a, b| a.top().total_cmp(&b.top()));
    for ((bar, lit), fill) in shown.bars().iter().zip(lit).zip([0.0, 0.25, 1.0]) {
        assert_eq!(bar.min, lit.min);
        assert!((lit.width() - bar.width() * fill).abs() < 0.1, "{lit:?}");
    }
}

#[test]
fn an_automated_parameter_has_its_mark_beside_the_bar() {
    // `A` makes a lane for the selected parameter and opens the Arrangement.
    let (mut app, grid) = synth(SIZES[0], "j j j A");
    app.dispatch(Action::ScreenInstrument);
    let shown = Shown::of(&app, grid);
    let marked = shown.inst.rows.iter().position(|r| r.mark.is_some());
    let bar = shown.geom().bar(marked.expect("a mark") as u16);
    let cell = CellRect::new(bar.x + bar.w + 1, bar.y, 1, 1);
    let ink = shown.picture.ink("A", grid.rect(cell));
    assert_eq!(ink, Some(theme::YELLOW));
}

/// The line goes from left to right and has the heights of `curve`, up.
#[track_caller]
fn assert_shape(line: &[Pos2], curve: &Curve) {
    assert!(line.is_sorted_by(|a, b| a.x < b.x));
    let (low, high) =
        curve
            .points
            .iter()
            .zip(line)
            .fold((None, None), |(low, high), (value, at)| {
                let pair = Some((*value, at.y));
                let lower = low.is_none_or(|(v, _)| *value < v);
                let higher = high.is_none_or(|(v, _)| *value > v);
                (
                    if lower { pair } else { low },
                    if higher { pair } else { high },
                )
            });
    let ((low, bottom), (high, top)) = (low.unwrap(), high.unwrap());
    assert!(bottom > top + 10.0, "upright: {bottom} {top}");
    for (value, at) in curve.points.iter().zip(line) {
        let y = bottom + (top - bottom) * (value - low) / (high - low);
        assert!((at.y - y).abs() < 0.1, "{value} at {at:?}, not {y}");
    }
}

#[test]
fn the_curves_fill_their_plots_and_stay_inside() {
    for size in SIZES {
        let (app, grid) = synth(size, "");
        let shown = Shown::of(&app, grid);
        let plots = grid.rect(shown.geom().plots());
        let mut below = plots.top();
        for (colour, curve) in [
            (theme::GREEN, &shown.inst.env_amp),
            (theme::CYAN, &shown.inst.filter),
            (theme::MAGENTA, &shown.inst.wave),
        ] {
            let lines = shown.picture.curves(colour);
            let [line] = &lines[..] else {
                panic!("{} lines", lines.len());
            };
            assert_eq!(line.len(), curve.points.len());
            assert_shape(line, curve);
            let bounds = Rect::from_points(line);
            assert!(plots.contains_rect(bounds), "{bounds:?} in {plots:?}");
            assert!(bounds.width() > plots.width() * 0.9, "{bounds:?}");
            // One below another.
            assert!(bounds.top() > below, "{bounds:?} below {below}");
            below = bounds.bottom();
        }
        assert_shape(
            &shown.picture.curves(theme::YELLOW)[0],
            &shown.inst.env_filter,
        );
        // The cutoff is a line at its place on the filter's axis.
        let filter = Rect::from_points(&shown.picture.curves(theme::CYAN)[0]);
        let x = filter.left() + shown.inst.filter.marks[0] * filter.width();
        let marks = shown.picture.uprights(theme::MUTED);
        assert!(marks.iter().any(|m| (m - x).abs() < 0.5), "{x} {marks:?}");
        for title in ["ENV", "FILTER", "WAVE"] {
            assert!(shown.picture.shows(title), "{title}");
        }
    }
}

#[test]
fn a_curve_is_broken_where_it_has_no_value() {
    let (app, grid) = synth(SIZES[0], "");
    let shown = Shown::changed(&app, grid, |inst| {
        inst.filter = Curve {
            points: vec![0.5, 0.6, f32::NAN, 0.7, f32::INFINITY, 9.0, -9.0],
            marks: vec![f32::NAN],
        };
    });
    let lines = shown.picture.curves(theme::CYAN);
    let sizes: Vec<usize> = lines.iter().map(Vec::len).collect();
    assert_eq!(sizes, [2, 2]);
    assert_eq!(shown.picture.discs(theme::CYAN).len(), 1, "the lone value");
    // What is off the scale is held at its ends.
    let plots = grid.rect(shown.geom().plots());
    for point in lines.concat() {
        assert!(plots.contains(point), "{point:?}");
    }
}

#[test]
fn a_sound_without_a_curve_gets_no_plot_for_it() {
    let (app, grid) = synth(SIZES[0], "");
    // A string has no wave.
    let string = Shown::changed(&app, grid, |inst| inst.wave = Curve::default());
    assert!(!string.picture.shows("WAVE"));
    assert!(string.picture.shows("FILTER"));
    assert!(string.picture.curves(theme::MAGENTA).is_empty());
    // A cymbal has none of them.
    let cymbal = Shown::changed(&app, grid, |inst| {
        for curve in [
            &mut inst.env_amp,
            &mut inst.env_filter,
            &mut inst.env_mod,
            &mut inst.filter,
            &mut inst.wave,
        ] {
            *curve = Curve::default();
        }
    });
    for axis in ["log time", "20 kHz", "one cycle"] {
        assert!(!cymbal.picture.shows(axis), "{axis}");
    }
}

#[test]
fn the_mod_envelope_is_named_only_when_it_is_drawn() {
    let (app, grid) = synth(SIZES[0], "");
    let legend = |shown: &Shown| {
        let texts = shown.picture.texts();
        texts.iter().any(|(text, ..)| text == "mod")
    };
    assert!(!legend(&Shown::of(&app, grid)));
    let shown = Shown::changed(&app, grid, |inst| inst.env_mod = inst.env_amp.clone());
    assert!(legend(&shown));
    assert_eq!(shown.picture.curves(theme::RED).len(), 1);
}

#[test]
fn the_mod_slots_are_drawn_where_they_are_pressed() {
    for size in SIZES {
        // Slot 2: a source, a destination, an amount, and what scales it.
        let (app, grid) = synth(size, "m j l l l l ] l l ] enter - 5 0 enter ] l l");
        let shown = Shown::of(&app, grid);
        let page = shown.inst.matrix.as_ref().unwrap();
        let geom = shown.matrix();
        for (i, field) in ModField::ALL.into_iter().enumerate() {
            let cell = ModCell { slot: 1, field };
            let value = &page.slots[1].cells[i];
            assert_ne!(value, &page.slots[0].cells[i], "{field:?} was set");
            let hit = shown.hit_text(value, geom.cell(cell));
            assert_eq!(hit, Some(Target::ModCell { cell }), "{value}");
            assert_eq!(shown.lit(geom.cell(cell)), cell == page.selected);
        }
        assert_eq!(shown.bars().len(), page.slots.len());
        for (bar, slot) in shown.bars().into_iter().zip(0..) {
            assert_bar(
                &shown,
                bar,
                |t| matches!(t, Target::ModBar { slot: s, .. } if s == slot),
            );
        }
        for (field, name) in ModField::ALL
            .into_iter()
            .zip(["From", "To", "Amount", "Scaled by"])
        {
            let head = grid.rect(geom.head(field));
            assert_eq!(shown.picture.ink(name, head), Some(theme::CYAN), "{name}");
        }
        let sentence = page.sentence.as_str();
        assert!(shown.picture.shows(sentence), "{sentence}");
        for routing in page.always_on.as_ref().unwrap() {
            assert!(shown.picture.shows(routing), "{routing}");
        }
        assert!(!shown.picture.shows("20 kHz"), "no plots");
    }
}

#[test]
fn a_mod_slot_shows_its_amount_its_changes_and_its_mark() {
    let (app, grid) = synth(SIZES[0], "m");
    let shown = Shown::changed(&app, grid, |inst| {
        let slots = &mut inst.matrix.as_mut().unwrap().slots;
        slots[2].fill = 0.75;
        slots[2].mark = Some(AutoMark::Off);
        slots[2].cells[1] = "Cutoff".to_owned();
        slots[2].changed[1] = true;
        slots[3].cells[1] = "Pan".to_owned();
        slots[3].changed[1] = false;
    });
    let geom = shown.matrix();
    let bar = grid.rect(geom.bar(2));
    let mut lit = shown.picture.blocks(theme::CYAN).into_iter();
    let lit = lit.find(|b| bar.contains_rect(*b)).expect("a lit bar");
    assert!((lit.width() - bar.width() * 0.75).abs() < 0.1, "{lit:?}");
    // The lane is off.
    let mark = shown.picture.ink("A", grid.rect(geom.mark(2)));
    assert_eq!(mark, Some(theme::DIM));
    for (slot, text, colour) in [(2, "Cutoff", theme::BRIGHT), (3, "Pan", theme::TEXT)] {
        let field = ModField::To;
        let cell = grid.rect(geom.cell(ModCell { slot, field }));
        assert_eq!(shown.picture.ink(text, cell), Some(colour), "{text}");
    }
}

#[test]
fn the_mod_page_says_why_a_slot_is_silent() {
    let (app, grid) = synth(SIZES[0], "m");
    let shown = Shown::changed(&app, grid, |inst| {
        let page = inst.matrix.as_mut().unwrap();
        page.reason = Some("Osc 2 is off.".to_owned());
        page.always_on = Some(Vec::new());
    });
    let reason = grid.rect(shown.matrix().reason());
    let ink = shown.picture.ink("Osc 2 is off.", reason);
    assert_eq!(ink, Some(theme::YELLOW));
    assert!(shown.picture.shows("nothing"));
}

#[test]
fn the_header_of_a_pad_has_its_arrows_where_they_are_pressed() {
    for size in SIZES {
        let (app, grid) = full_snare(size);
        let shown = Shown::of(&app, grid);
        let header = shown.geom().header();
        for (arrow, next) in [("<", false), (">", true)] {
            let hit = shown.hit_text(arrow, header);
            assert_eq!(hit, Some(Target::PadArrow { next }));
        }
        for text in [
            "Snare",
            "muted  2 effects",
            "(note 38, 2 of 6)  kit Basic Kit",
        ] {
            assert!(shown.picture.shows(text), "{text}");
        }
        // Nothing lies over the arrows.
        assert!(shown.picture.find("pad ").left() > grid.rect(header).left() + 5.0 * grid.cell.x);
    }
}

#[test]
fn the_header_names_the_note_that_is_auditioned_and_who_shares_the_sound() {
    let (app, grid) = synth(SIZES[0], "");
    let shown = Shown::changed(&app, grid, |inst| {
        inst.audition = Some(60);
        inst.shared_by_tracks = 3;
    });
    assert!(shown.picture.shows("track Pad (from Pattern)"));
    assert!(shown.picture.shows("ms)  shared by 3 tracks"));
    assert!(shown.picture.shows("AUD C4 (gate"));
    // The header of a pad is long, so what is shared goes first there.
    let (app, grid) = full_snare(SIZES[0]);
    let shown = Shown::changed(&app, grid, |inst| {
        inst.audition = Some(60);
        inst.shared_by_tracks = 3;
    });
    assert!(shown.picture.shows("shared by 3 tracks  AUD C4"));
}

/// A row of the Channel page is drawn on `line`, and so are its parts.
#[track_caller]
fn assert_channel_row(shown: &Shown, row: &ChannelRowView, line: CellRect) {
    let part_of = |text: &str| match shown.hit_text(text, line) {
        Some(Target::ChannelRow { row: hit, part }) => {
            assert_eq!(Some(hit), row.row);
            Some(part)
        }
        other => {
            assert_eq!(other, None);
            None
        }
    };
    let body = row.row.map(|_| RowPart::Body);
    assert_eq!(part_of(row.label.trim()), body, "{}", row.label);
    if row.removable {
        assert_eq!(part_of("x"), Some(RowPart::Remove), "{}", row.label);
    }
    if let Some(ChannelRow::Insert(_)) = row.row {
        assert_eq!(part_of(&row.value_text), Some(RowPart::Bypass));
    }
}

#[test]
fn every_row_of_the_channel_is_drawn_where_it_is_pressed() {
    for size in SIZES {
        let (app, grid) = full_snare(size);
        let shown = Shown::of(&app, grid);
        let channel = shown.inst.channel.as_ref().unwrap();
        let rows = channel.rows.iter().enumerate().skip(channel.first);
        let rows = rows.take(usize::from(shown.geom().rows()));
        for (dy, (at, row)) in rows.enumerate().filter(|(_, (_, r))| !r.label.is_empty()) {
            let line = shown.line(dy);
            assert_channel_row(&shown, row, line);
            assert_eq!(shown.lit(line), at == channel.selected, "{}", row.label);
        }
        assert_eq!(shown.bars().len(), 3, "level, pan and send");
        for bar in shown.bars() {
            let on_bar = |t| {
                let Target::ChannelRow { part, .. } = t else {
                    return false;
                };
                matches!(part, RowPart::Bar(_))
            };
            assert_bar(&shown, bar, on_bar);
        }
    }
}

#[test]
fn the_effect_editor_covers_the_plots_and_is_drawn_where_it_is_pressed() {
    for size in SIZES {
        let (mut app, grid) = full_snare(size);
        // Up to the first row, then down to the compressor.
        keys(&mut app, "k k k k k k k k j j j j e j");
        let shown = Shown::of(&app, grid);
        let editor = shown.inst.editor.as_ref().expect("the editor");
        let geom = shown.editor();
        let close = shown.hit_text("[x]", geom.close().unwrap());
        assert_eq!(close, Some(Target::EditorClose));
        let state = shown.picture.find("state                        on");
        assert_eq!(shown.hit(state.center()), Some(Target::EditorState));
        assert_eq!(geom.visible().len(), editor.rows.len());
        // They start below the state and a blank line.
        let first = geom.state_line().unwrap().y + 2;
        for (y, (index, row)) in (first..).zip(editor.rows.iter().enumerate()) {
            let line = CellRect::new(geom.panel().x, y, 1, 1);
            let hit = shown.hit_text(&row.label, line);
            assert_eq!(hit, Some(Target::EditorRow { index }), "{}", row.label);
        }
        // The plots are gone; the list and its effect stay.
        assert!(!shown.picture.shows("20 kHz"));
        let channel = shown.inst.channel.as_ref().unwrap();
        let edited = shown.line(channel.selected - channel.first);
        shown.hit_text("1 Compressor", edited);
        assert!(!shown.lit(edited), "the editor has the keys");
        let outlines = shown.picture.outlines(theme::CYAN);
        assert_eq!(outlines, [grid.rect(edited)]);
        // Its state has a line of its own, so the title does not say it.
        let bypassed = Shown::changed(&app, grid, |inst| {
            inst.editor.as_mut().unwrap().bypassed = true;
        });
        assert!(!bypassed.picture.shows("[bypassed]"));
        let row = grid.rect(geom.panel().inner()).x_range();
        let bars = shown.bars();
        let bars: Vec<_> = bars.iter().filter(|b| row.contains(b.left())).collect();
        assert_eq!(bars.len(), editor.rows.len());
        for bar in bars {
            assert_bar(&shown, *bar, |t| matches!(t, Target::EditorBar { .. }));
        }

        // A value is typed on the last line of the panel.
        keys(&mut app, "enter 4");
        let shown = Shown::of(&app, grid);
        let typed = shown.picture.find("Ratio (ratio)> 4");
        let inner = grid.rect(shown.editor().panel().inner());
        assert!(
            (typed.bottom() - inner.bottom()).abs() < grid.cell.y,
            "{typed:?}"
        );
    }
}
