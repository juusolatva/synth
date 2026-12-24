//! Keeping the terminal's kitty keyboard flags in step with what the app
//! wants: key releases while the letter keys play.

use std::time::Duration;

use app_core::App;
use ratatui::crossterm::event;
use ratatui::crossterm::terminal::supports_keyboard_enhancement;

use crate::terminal::TerminalGuard;

/// Pushes or pops the key flags as the app wants them. Before the first push
/// the terminal is asked once whether it supports them (up to 2 s if it never
/// answers); the keys already waiting are handled first, without releases.
pub fn sync(
    app: &mut App,
    term: &mut TerminalGuard,
    now_ms: &impl Fn() -> u64,
) -> std::io::Result<()> {
    if app.wants_key_releases() && app.key_releases().is_none() {
        while !app.should_quit() && event::poll(Duration::ZERO)? {
            crate::dispatch_event(app, &event::read()?, now_ms());
        }
        app.set_key_releases(supports_keyboard_enhancement().unwrap_or(false));
    }
    let on = app.wants_key_releases() && app.key_releases() == Some(true);
    if on != term.releases() {
        term.set_releases(on)?;
    }
    Ok(())
}
