//! The frame loop: native events to the app, the app's time and devices, and
//! the window's own affairs. No application logic.

use std::time::{Duration, Instant};

use app_core::{
    Action, App, AudioView, Button, Mode, Pointer, PointerKind, PointerShape, Screen, ViewSnapshot,
};
use eframe::egui::{self, Context, CursorIcon, Event, Ui, ViewportCommand};
use frontend::Devices;
use frontend::signals::StopFlag;

use crate::draw;
use crate::grid::Grid;
use crate::input::{Input, Translator};

/// The frame interval while something moves, and while nothing does.
const BUSY: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_millis(100);
/// How long after the last input frames stay fast: notes end and messages go
/// by the app's own clock.
const BUSY_AFTER_INPUT_MS: u64 = 2_000;
/// Peaks at or below this are silent, in dBFS.
const SILENT_DB: f32 = -60.0;

pub struct Shell<'a> {
    app: &'a mut App,
    io: &'a mut Devices,
    stop: StopFlag,
    start: Instant,
    translator: Translator,
    /// Events that no frame has handled yet.
    events: Vec<Event>,
    grid: Option<Grid>,
    last_input_ms: u64,
    /// The window's title as last set.
    title: String,
}

impl<'a> Shell<'a> {
    pub fn new(app: &'a mut App, io: &'a mut Devices, stop: StopFlag) -> Self {
        Self {
            app,
            io,
            stop,
            start: Instant::now(),
            translator: Translator::default(),
            events: Vec::new(),
            grid: None,
            last_input_ms: 0,
            title: String::new(),
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// One frame of the app on a window of `grid`.
    fn step(&mut self, grid: Grid, now_ms: u64) {
        self.grid = Some(grid);
        self.app.set_viewport(grid.viewport());
        self.app.set_now_ms(now_ms);
        for event in std::mem::take(&mut self.events) {
            for input in self.translator.translate(&event, &grid) {
                // After a quit the rest is not for this session.
                if self.app.should_quit() {
                    return;
                }
                self.last_input_ms = now_ms;
                self.give(input, &grid);
            }
        }
        self.app.tick(now_ms);
        self.io.supervise(self.app);
        if self.stop.is_set() {
            self.app.terminate();
        }
    }

    fn give(&mut self, input: Input, grid: &Grid) {
        match input {
            Input::Key(key) => self.app.dispatch_input(key),
            Input::FocusLost => self.app.release_keys(),
            Input::Pointer(pointer) => self.point(pointer, grid),
        }
    }

    /// A pointer event: a press on a tab, or whatever the app makes of it.
    fn point(&mut self, pointer: Pointer, grid: &Grid) {
        if grid.too_small() {
            // Nothing is drawn; the app cancels a drag.
            self.app.dispatch_pointer(pointer);
            return;
        }
        let view = self.app.view();
        if let Some(screen) = tab_press(pointer, &view, grid).filter(|_| self.app.mouse_enabled()) {
            self.app.dispatch(screen);
        } else {
            self.app.dispatch_pointer(pointer);
        }
    }

    /// The mouse pointer's look, by what a press would take where it is.
    fn cursor(&self, view: &ViewSnapshot, grid: &Grid) -> CursorIcon {
        match self.app.pointer_shape(view, self.translator.spot(grid)) {
            PointerShape::Arrow => CursorIcon::Default,
            PointerShape::ResizeSideways => CursorIcon::ResizeHorizontal,
        }
    }

    /// The close button is `q`: it does not close over unsaved changes.
    fn close_requested(&mut self, ctx: &Context) {
        if !self.app.should_quit() {
            self.app.dispatch(Action::Quit);
        }
        if !self.app.should_quit() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }

    fn set_title(&mut self, ctx: &Context, title: &str) {
        if self.title != title {
            title.clone_into(&mut self.title);
            let title = format!("{title} - synth");
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
    }

    fn frame_interval(&self, view: &ViewSnapshot) -> Duration {
        let since_input = self.now_ms().saturating_sub(self.last_input_ms);
        if since_input < BUSY_AFTER_INPUT_MS || moves(view) {
            BUSY
        } else {
            IDLE
        }
    }
}

/// Whether the picture changes by itself.
fn moves(view: &ViewSnapshot) -> bool {
    let sounding =
        matches!(&view.audio, AudioView::Running { peak_hold_db, .. } if *peak_hold_db > SILENT_DB);
    view.transport.playing || view.transport.recording || sounding
}

/// Whether the tabs can be clicked: not under an overlay, nor while the keys go
/// to a text.
fn tabs_open(view: &ViewSnapshot) -> bool {
    let typing = matches!(view.mode, Mode::Command | Mode::Text);
    let covers = [
        view.picker.is_some(),
        view.help.is_some(),
        view.question.is_some(),
    ];
    !typing && !covers.contains(&true)
}

/// The screen whose tab `pointer` presses.
fn tab_press(pointer: Pointer, view: &ViewSnapshot, grid: &Grid) -> Option<Action> {
    let pressed = pointer.kind == PointerKind::Down(Button::Left);
    if !pressed || !tabs_open(view) {
        return None;
    }
    let (col, _) = grid.areas().tabs.rel(pointer.col, pointer.row)?;
    Some(match draw::tab_at(col)? {
        Screen::Arrangement => Action::ScreenArrangement,
        Screen::Pattern => Action::ScreenPattern,
        Screen::Instrument => Action::ScreenInstrument,
        Screen::Mixer => Action::ScreenMixer,
    })
}

impl eframe::App for Shell<'_> {
    /// Takes the events of each frame away from egui, which has no use for them
    /// here. While the window is hidden eframe keeps what this leaves and gives
    /// it again with the next frame, so anything left would be handled twice.
    fn raw_input_hook(&mut self, _ctx: &Context, raw_input: &mut egui::RawInput) {
        self.events.append(&mut raw_input.events);
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let grid = Grid::new(ctx.viewport_rect().size(), draw::cell_size(ctx));
        self.step(grid, self.now_ms());
        if ctx.input(|i| i.viewport().close_requested()) {
            self.close_requested(ctx);
        } else if self.app.should_quit() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        // Also when no `ui` follows, because the window is hidden.
        ctx.request_repaint_after(IDLE);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let Some(grid) = self.grid else {
            return;
        };
        let view = self.app.view();
        draw::draw(ui.painter(), &grid, &view);
        ui.ctx().set_cursor_icon(self.cursor(&view, &grid));
        self.set_title(ui.ctx(), &view.title);
        ui.ctx().request_repaint_after(self.frame_interval(&view));
    }
}

#[cfg(test)]
mod tests;
