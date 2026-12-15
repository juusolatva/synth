/// The top-level screens (PLAN.md 6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Arrangement,
    Pattern,
    Instrument,
    Mixer,
}

impl Screen {
    /// All screens in tab order.
    pub const ALL: [Self; 4] = [
        Self::Arrangement,
        Self::Pattern,
        Self::Instrument,
        Self::Mixer,
    ];

    /// Short label for tabs and the status line.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Arrangement => "Arr",
            Self::Pattern => "Pat",
            Self::Instrument => "Inst",
            Self::Mixer => "Mix",
        }
    }
}

/// Semantic user intents. Frontends map keys and mouse events to these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    ShowScreen(Screen),
    NextScreen,
    PrevScreen,
}

/// Read-only data a frontend needs to draw one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSnapshot {
    pub title: String,
    pub screen: Screen,
    pub status: String,
}

/// Application state. M0 holds only navigation; later milestones add the
/// project, undo history, engine handle and outbox.
#[derive(Debug, Default)]
pub struct App {
    screen: Screen,
    should_quit: bool,
}

impl App {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The single entry point for user input.
    pub fn dispatch(&mut self, action: Action) {
        match action {
            Action::Quit => self.should_quit = true,
            Action::ShowScreen(screen) => self.screen = screen,
            Action::NextScreen => self.screen = self.cycle(1),
            Action::PrevScreen => self.screen = self.cycle(Screen::ALL.len() - 1),
        }
    }

    /// Called once per frame. Later: drains engine events and garbage, updates
    /// meter ballistics and flushes the outbox.
    pub fn tick(&mut self) {}

    #[must_use]
    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    #[must_use]
    pub fn view(&self) -> ViewSnapshot {
        ViewSnapshot {
            title: "synth".to_owned(),
            screen: self.screen,
            status: format!("NORMAL  {}    q:quit  1-4/Tab:screens", self.screen.label()),
        }
    }

    fn cycle(&self, step: usize) -> Screen {
        let len = Screen::ALL.len();
        let current = Screen::ALL
            .iter()
            .position(|s| *s == self.screen)
            .unwrap_or(0);
        Screen::ALL[(current + step) % len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_arrangement_and_running() {
        let app = App::new();
        assert!(!app.should_quit());
        assert_eq!(app.view().screen, Screen::Arrangement);
    }

    #[test]
    fn quit_sets_flag() {
        let mut app = App::new();
        app.dispatch(Action::Quit);
        assert!(app.should_quit());
    }

    #[test]
    fn screen_navigation_wraps() {
        let mut app = App::new();
        app.dispatch(Action::PrevScreen);
        assert_eq!(app.view().screen, Screen::Mixer);
        app.dispatch(Action::NextScreen);
        assert_eq!(app.view().screen, Screen::Arrangement);
        app.dispatch(Action::ShowScreen(Screen::Instrument));
        assert_eq!(app.view().screen, Screen::Instrument);
        for _ in 0..4 {
            app.dispatch(Action::NextScreen);
        }
        assert_eq!(app.view().screen, Screen::Instrument);
    }
}
