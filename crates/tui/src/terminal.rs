//! Terminal setup and guaranteed restore.
//!
//! `ratatui::init` enters raw mode and the alternate screen and installs a
//! panic hook that restores the terminal before the panic message prints.
//! Binaries build with `panic = "abort"`, and the hook still runs before the
//! abort, so a panic never leaves the terminal broken. [`TerminalGuard`]
//! restores on every normal and error exit path through `Drop`.
//!
//! Later milestones extend `Drop` and the panic hook to pop kitty keyboard
//! flags (M2/M14) and to fade out the audio engine.

use ratatui::DefaultTerminal;

/// Owns the terminal for the lifetime of the UI and restores it on drop.
#[derive(Debug)]
pub struct TerminalGuard {
    terminal: DefaultTerminal,
}

impl TerminalGuard {
    /// Enters raw mode and the alternate screen.
    ///
    /// # Panics
    /// If the terminal cannot be initialised (for example stdout is not a tty).
    /// The panic hook restores whatever was already changed.
    pub fn new() -> Self {
        Self {
            terminal: ratatui::init(),
        }
    }

    pub fn terminal(&mut self) -> &mut DefaultTerminal {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        ratatui::restore();
    }
}
