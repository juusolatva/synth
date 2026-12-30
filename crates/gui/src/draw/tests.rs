//! What the shapes of a frame say, without a window: texts and blocks at the
//! places that app-core's geometry gives, which are the ones it hit-tests.

use app_core::{Action, App, ArrGeom, KeyChord, ViewSnapshot};
use eframe::egui::{
    Color32, Event, Key, Modifiers, Pos2, RawInput, Rect, Shape, Ui, ViewportCommand,
    epaint::{ClippedShape, ColorMode},
    pos2,
};

use super::*;

/// A frame drawn on a grid.
pub(crate) struct Picture {
    shapes: Vec<ClippedShape>,
}

/// The font's cell, measured as in a window.
pub(crate) fn font_cell() -> Vec2 {
    let mut cell = Vec2::ZERO;
    shapes_of(Default::default(), |ui| cell = cell_size(ui.ctx()));
    cell
}

/// One frame of egui without a window.
fn shapes_of(input: RawInput, ui: impl FnMut(&mut Ui)) -> Vec<ClippedShape> {
    let mut output = Context::default().run_ui(input, ui);
    // Nothing paints them, and egui insists on knowing.
    output.textures_delta.clear();
    std::mem::take(&mut output.shapes)
}

pub(crate) fn grid_of(cols: u16, rows: u16) -> Grid {
    let cell = font_cell();
    let window = vec2(f32::from(cols) + 0.5, f32::from(rows) + 0.5) * cell;
    let grid = Grid::new(window, cell);
    assert_eq!((grid.cols, grid.rows), (cols, rows));
    grid
}

impl Picture {
    pub(crate) fn of(view: &ViewSnapshot, grid: Grid) -> Self {
        let window = grid.rect(grid.area());
        let input = RawInput {
            screen_rect: Some(window),
            ..Default::default()
        };
        Self {
            shapes: shapes_of(input, |ui| draw(ui.painter(), &grid, view)),
        }
    }

    /// Every text, where it starts and the part of the window it may use.
    pub(crate) fn texts(&self) -> Vec<(String, Rect, Rect)> {
        let text = |shape: &ClippedShape| match &shape.shape {
            Shape::Text(t) => {
                let rect = Rect::from_min_size(t.pos, t.galley.size());
                Some((t.galley.text().to_owned(), rect, shape.clip_rect))
            }
            _ => None,
        };
        self.shapes.iter().filter_map(text).collect()
    }

    pub(crate) fn shows(&self, wanted: &str) -> bool {
        self.texts().iter().any(|(text, ..)| text.contains(wanted))
    }

    /// The rectangle of the first text that contains `wanted`.
    pub(crate) fn find(&self, wanted: &str) -> Rect {
        let texts = self.texts();
        let found = texts.iter().find(|(text, ..)| text.contains(wanted));
        found
            .unwrap_or_else(|| panic!("no {wanted:?} in {texts:?}"))
            .1
    }

    /// The colour of the text `wanted` that starts in `cell`.
    pub(crate) fn ink(&self, wanted: &str, cell: Rect) -> Option<Color32> {
        self.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == wanted && cell.contains(t.pos) => {
                Some(t.galley.job.sections[0].format.color)
            }
            _ => None,
        })
    }

    /// The boxes of the discs of `colour`.
    pub(crate) fn discs(&self, colour: Color32) -> Vec<Rect> {
        let disc = |shape: &ClippedShape| match &shape.shape {
            Shape::Circle(c) if c.fill == colour => Some(Rect::from_center_size(
                c.center,
                Vec2::splat(c.radius * 2.0),
            )),
            _ => None,
        };
        self.shapes.iter().filter_map(disc).collect()
    }

    /// The x of the upright lines of `colour`.
    pub(crate) fn uprights(&self, colour: Color32) -> Vec<f32> {
        let line = |shape: &ClippedShape| match &shape.shape {
            Shape::LineSegment { points, stroke } if stroke.color == colour => {
                (points[0].x == points[1].x).then_some(points[0].x)
            }
            _ => None,
        };
        self.shapes.iter().filter_map(line).collect()
    }

    /// The points of the bent lines of `colour`.
    pub(crate) fn curves(&self, colour: Color32) -> Vec<Vec<Pos2>> {
        let curve = |shape: &ClippedShape| match &shape.shape {
            Shape::Path(p) if p.stroke.color == ColorMode::Solid(colour) => Some(p.points.clone()),
            _ => None,
        };
        self.shapes.iter().filter_map(curve).collect()
    }

    /// The outlines of `colour`.
    pub(crate) fn outlines(&self, colour: Color32) -> Vec<Rect> {
        let outline = |shape: &ClippedShape| match &shape.shape {
            Shape::Rect(r) if r.stroke.color == colour && r.stroke.width > 0.0 => Some(r.rect),
            _ => None,
        };
        self.shapes.iter().filter_map(outline).collect()
    }

    /// Whether the left and the right corners of the block `rect` are round.
    pub(crate) fn round_ends(&self, rect: Rect) -> (bool, bool) {
        let corners = |shape: &ClippedShape| match &shape.shape {
            Shape::Rect(r) if r.rect == rect => Some(r.corner_radius),
            _ => None,
        };
        let corners = self.shapes.iter().find_map(corners).expect("the block");
        (corners.nw > 0, corners.ne > 0)
    }

    /// The filled rectangles of `colour`.
    pub(crate) fn blocks(&self, colour: Color32) -> Vec<Rect> {
        let block = |shape: &ClippedShape| match &shape.shape {
            Shape::Rect(r) if r.fill == colour => Some(r.rect),
            _ => None,
        };
        self.shapes.iter().filter_map(block).collect()
    }
}

/// The app on the demo song at `cols` x `rows` cells.
pub(crate) fn demo(cols: u16, rows: u16) -> (App, Grid) {
    let grid = grid_of(cols, rows);
    let song = concat!(env!("CARGO_MANIFEST_DIR"), "/../../songs/demo.song.ron");
    let song = app_core::load_song(song.as_ref()).unwrap();
    let mut app = App::with_project(song, None);
    app.set_mouse(true);
    app.set_viewport(grid.viewport());
    app.dispatch(Action::ScreenArrangement);
    (app, grid)
}

pub(crate) fn type_keys(app: &mut App, keys: &str) {
    for c in keys.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
}

const SIZES: [(u16, u16); 2] = [(100, 30), (190, 40)];

#[test]
fn a_character_is_as_wide_as_a_cell() {
    let (app, grid) = demo(100, 30);
    let tab = Picture::of(&app.view(), grid).find("1 Arr");
    let wide = 6.0 * grid.cell.x;
    assert!((tab.width() - wide).abs() < 1.0, "{} {wide}", tab.width());
    assert!(tab.height() <= grid.cell.y);
}

#[test]
fn the_tabs_are_drawn_where_they_are_pressed() {
    let (app, grid) = demo(100, 30);
    let picture = Picture::of(&app.view(), grid);
    for screen in Screen::ALL {
        let cell = grid.cell_at(picture.find(&format!(" {}", screen.label())).center());
        assert_eq!(cell.y, grid.areas().tabs.y);
        assert_eq!(tab_at(cell.x), Some(screen));
    }
    assert_eq!(tab_at(99), None);
}

#[test]
fn every_clip_is_drawn_over_the_cells_that_take_its_clicks() {
    for (cols, rows) in SIZES {
        let (mut app, grid) = demo(cols, rows);
        // A second track with a clip of its own.
        type_keys(&mut app, "Tn");
        let view = app.view();
        let picture = Picture::of(&view, grid);
        let arr = view.arrangement.as_ref().unwrap();
        let geom = ArrGeom::new(grid.areas().body);
        let mut seen = 0;
        for (row, track) in (0..).zip(&arr.tracks) {
            let blocks = picture.blocks(theme::track(track.colour));
            for clip in &track.clips {
                let x = grid.at(f32::from(geom.lanes().x), 0.0).x;
                let left = x + clip.start_eighths as f32 / 8.0 * grid.cell.x;
                let top = grid.at(0.0, f32::from(geom.track_top(row))).y;
                let near = |r: &&Rect| (r.left() - left).abs() < 1.0 && (r.top() - top).abs() < 2.0;
                let block = blocks.iter().find(near).expect("a block for the clip");
                let cell = grid.cell_at(block.center());
                let hit = app_core::hit_arr(&geom, arr, (cell.x, cell.y));
                let Some(app_core::Target::ArrClip { id, .. }) = hit else {
                    panic!("{hit:?}");
                };
                assert_eq!(id, clip.id);
                seen += 1;
            }
        }
        assert!(seen >= 3, "{seen} clips at {cols}x{rows}");
    }
}

/// Every number that is drawn starts at its column of `row`.
pub(crate) fn assert_ruler(picture: &Picture, row: Rect, marks: &[app_core::RulerMark]) {
    let cell = font_cell();
    let texts = picture.texts();
    let numbers: Vec<_> = texts
        .iter()
        .filter(|(text, rect, _)| row.contains(rect.min) && text.parse::<u32>().is_ok())
        .collect();
    assert!(numbers.len() >= 3, "{numbers:?}");
    for (text, rect, _) in &numbers {
        let at_mark = |m: &&app_core::RulerMark| {
            (row.left() + f32::from(m.col) * cell.x - rect.left()).abs() < 0.5
        };
        let mark = marks.iter().find(at_mark).expect("a mark at the number");
        assert_eq!(&mark.label, text);
    }
}

#[test]
fn the_ruler_numbers_the_columns_that_seek_there() {
    for (cols, rows) in SIZES {
        let (app, grid) = demo(cols, rows);
        let view = app.view();
        let arr = view.arrangement.as_ref().unwrap();
        let geom = ArrGeom::new(grid.areas().body);
        let row = CellRect {
            y: geom.ruler_row().y,
            h: 1,
            ..geom.lanes()
        };
        let picture = Picture::of(&view, grid);
        assert_ruler(&picture, grid.rect(row), &arr.ruler);
        let headers = CellRect {
            x: 1,
            w: row.x - 1,
            ..row
        };
        let headers = grid.rect(headers).shrink(1.0);
        let texts = picture.texts();
        let stray = texts.iter().find(|(_, rect, _)| headers.contains(rect.min));
        assert!(stray.is_none(), "{stray:?} in {headers:?}");
    }
}

#[test]
fn notes_stay_inside_a_clip_that_ends_within_a_cell() {
    let (app, grid) = demo(100, 30);
    let mut view = app.view();
    let track = &mut view.arrangement.as_mut().unwrap().tracks[0];
    let colour = theme::track(track.colour);
    track.clips.truncate(1);
    let clip = &mut track.clips[0];
    // Starts and ends an eighth into a cell, with a note in every dot.
    clip.start_eighths += 1;
    clip.end_eighths = clip.start_eighths + 80;
    clip.preview = vec![u8::MAX; 11];
    let picture = Picture::of(&view, grid);
    let clip = picture.blocks(colour).into_iter();
    let clip = clip.max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    let notes = picture.blocks(theme::LABEL);
    assert_eq!(notes.len(), 4, "a bar in each line");
    for note in notes {
        assert!(clip.contains_rect(note), "{note:?} in {clip:?}");
    }
}

#[test]
fn nothing_is_written_outside_the_window() {
    for (cols, rows) in SIZES {
        let (mut app, grid) = demo(cols, rows);
        let window = grid.rect(grid.area()).expand(0.5);
        let mixer = Some(Action::ScreenMixer);
        for action in [
            None,
            mixer,
            Some(Action::ScreenPattern),
            Some(Action::ScreenInstrument),
            Some(Action::InstrumentModPage),
            Some(Action::HelpToggle),
        ] {
            if let Some(action) = action {
                app.dispatch(action);
            }
            let mut texts = Picture::of(&app.view(), grid).texts();
            // What has no room is cut off whole; blanks may lie anywhere.
            texts.retain(|(text, _, clip)| clip.is_positive() && !text.trim().is_empty());
            for (text, rect, clip) in texts {
                assert!(window.contains_rect(clip), "{text:?} {clip:?}");
                assert!(window.contains(rect.min), "{text:?} {rect:?}");
                assert!(clip.intersects(rect), "{text:?} {rect:?} {clip:?}");
            }
        }
    }
}

#[test]
fn ctrl_q_does_not_close_the_window() {
    let ctx = Context::default();
    set_up(&ctx);
    let ctrl_q = Event::Key {
        key: Key::Q,
        physical_key: None,
        pressed: true,
        repeat: false,
        // On Linux Ctrl is also what egui calls the command key.
        modifiers: Modifiers::CTRL | Modifiers::COMMAND,
    };
    let input = RawInput {
        events: vec![ctrl_q],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |_| {});
    output.textures_delta.clear();
    for viewport in output.viewport_output.values() {
        assert!(!viewport.commands.contains(&ViewportCommand::Close));
    }
}

#[test]
fn a_long_command_shows_its_end() {
    let (mut app, grid) = demo(100, 30);
    let long = format!(":w {}end", "x".repeat(200));
    type_keys(&mut app, &long);
    let picture = Picture::of(&app.view(), grid);
    let (_, rect, clip) = picture
        .texts()
        .into_iter()
        .find(|(text, ..)| text.ends_with("xend"))
        .unwrap();
    assert!((rect.right() - clip.right()).abs() < 1.0);
    assert!(rect.left() < 0.0);
}

#[test]
fn the_overlays_are_drawn_where_they_are_pressed() {
    let (mut app, grid) = demo(100, 30);
    app.dispatch(Action::ScreenPattern);
    type_keys(&mut app, "p");
    let view = app.view();
    let picker = view.picker.as_ref().expect("the sound picker");
    let picture = Picture::of(&view, grid);
    let cell = grid.cell_at(picture.find(&picker.items[2]).left_center());
    let geom = picker.geom(grid.area());
    assert_eq!(geom.item_at(cell.x, cell.y), Some(2));
}

#[test]
fn the_help_shows_its_page() {
    for (cols, rows) in SIZES {
        let (mut app, grid) = demo(cols, rows);
        type_keys(&mut app, "?");
        let view = app.view();
        let help = view.help.as_ref().expect("the help");
        let picture = Picture::of(&view, grid);
        for group in &help.groups {
            assert!(picture.shows(&group.title()) || help.total > help.rows);
        }
    }
}

#[test]
fn a_small_window_says_what_it_needs() {
    let (mut app, _) = demo(100, 30);
    let grid = grid_of(60, 20);
    app.set_viewport(grid.viewport());
    let picture = Picture::of(&app.view(), grid);
    assert!(picture.shows("Window too small: 60x20"));
    assert!(!picture.shows("1 Arr"));
}

#[test]
fn the_automation_panel_is_drawn_when_open() {
    let (mut app, grid) = demo(100, 30);
    app.dispatch_key(KeyChord::char('A'));
    let view = app.view();
    let auto = view.arrangement.as_ref().unwrap().automation.as_ref();
    let title = &auto.expect("the panel").title;
    assert!(Picture::of(&view, grid).shows(title));
}

mod arrangement;
mod instrument;
mod mixer;
mod pattern;
