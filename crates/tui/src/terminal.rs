//! Terminal setup and guaranteed restore.
//!
//! `ratatui::init` enters raw mode and the alternate screen and installs a
//! panic hook that restores the terminal before the panic message prints.
//! Binaries build with `panic = "abort"`, and the hook still runs before the
//! abort, so a panic never leaves the terminal broken. [`TerminalGuard`]
//! restores on every normal and error exit path through `Drop`.
//!
//! Mouse capture uses crossterm's `EnableMouseCapture` and
//! `DisableMouseCapture`. A wrapper around ratatui's hook switches it off
//! first, so the order on a panic is: capture off, terminal restored, message.
//! A crash that skips the hook leaves capture on; `reset` fixes the terminal.
//! There is no suspend handler (Ctrl-z is a key in raw mode); one added later
//! must pair a disable on suspend with an enable on resume.
//!
//! While the app wants key releases (piano mode), the kitty keyboard flags
//! are pushed and focus changes are reported. The terminal keeps a flag stack
//! per screen, so both `Drop` and the panic hook pop them before the alternate
//! screen is left.
//!
//! A later milestone may extend `Drop` and the panic hook to fade out the
//! audio engine.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::DefaultTerminal;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
    DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;

/// Whether the key flags are pushed: a static, so the panic hook can tell.
static RELEASES: AtomicBool = AtomicBool::new(false);

/// The kitty keyboard flags of piano mode. Alternate keys are needed for the
/// shifted bindings: without them Shift+l arrives as `l`.
fn key_flags() -> KeyboardEnhancementFlags {
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
        | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
}

/// Pushes or pops the key flags and focus reports through `out` when `on`
/// differs from `state`.
fn set_flags(out: &mut impl Write, state: &AtomicBool, on: bool) -> io::Result<()> {
    if state.load(Ordering::SeqCst) == on {
        return Ok(());
    }
    if on {
        // Marked first: a write that fails half way must still be popped.
        state.store(true, Ordering::SeqCst);
        execute!(
            out,
            PushKeyboardEnhancementFlags(key_flags()),
            EnableFocusChange
        )?;
    } else {
        execute!(out, PopKeyboardEnhancementFlags, DisableFocusChange)?;
        state.store(false, Ordering::SeqCst);
    }
    Ok(())
}

/// Owns the terminal for the lifetime of the UI and restores it on drop.
#[derive(Debug)]
pub struct TerminalGuard {
    terminal: DefaultTerminal,
    mouse: bool,
}

/// Switches mouse capture to `on` through `out` when it differs from `state`.
fn set_capture(out: &mut impl Write, state: &mut bool, on: bool) -> io::Result<()> {
    if *state == on {
        return Ok(());
    }
    if on {
        execute!(out, EnableMouseCapture)?;
    } else {
        execute!(out, DisableMouseCapture)?;
    }
    *state = on;
    Ok(())
}

/// The body of the panic hook: capture off and the cursor shown (ratatui's
/// restore does not show it, and drawing hides it), then the previous hook
/// (which restores the terminal and prints the message).
fn disable_then(previous: impl Fn(), out: &mut impl Write) {
    // A failed write must not stop the previous hook from running.
    let _ = execute!(out, DisableMouseCapture, Show);
    previous();
}

impl TerminalGuard {
    /// Enters raw mode and the alternate screen, with mouse capture on when
    /// `mouse` is set.
    ///
    /// # Errors
    /// If the terminal cannot be initialised (for example stdout is not a tty).
    pub fn new(mouse: bool) -> io::Result<Self> {
        let terminal = ratatui::try_init()?;
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = set_flags(&mut io::stdout(), &RELEASES, false);
            disable_then(|| previous(info), &mut io::stdout());
        }));
        let mut guard = Self {
            terminal,
            mouse: false,
        };
        // A failed switch leaves `mouse` false while the app says capture is
        // on; the main loop sees the difference on its first frame and retries,
        // and a failure there ends the app with that error.
        let _ = guard.set_mouse(mouse);
        Ok(guard)
    }

    pub fn terminal(&mut self) -> &mut DefaultTerminal {
        &mut self.terminal
    }

    /// Whether capture is on.
    pub fn mouse(&self) -> bool {
        self.mouse
    }

    /// Turns mouse capture on or off; nothing is written when it already is.
    pub fn set_mouse(&mut self, on: bool) -> io::Result<()> {
        set_capture(&mut io::stdout(), &mut self.mouse, on)
    }

    /// Whether the key flags are pushed.
    pub fn releases(&self) -> bool {
        RELEASES.load(Ordering::SeqCst)
    }

    /// Pushes or pops the key flags; nothing is written when they already are.
    pub fn set_releases(&mut self, on: bool) -> io::Result<()> {
        set_flags(&mut io::stdout(), &RELEASES, on)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = set_flags(&mut io::stdout(), &RELEASES, false);
        // Unconditional: it is harmless when capture is off.
        let _ = execute!(io::stdout(), DisableMouseCapture, Show);
        ratatui::restore();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn disable_text() -> String {
        let mut out = Vec::new();
        execute!(out, DisableMouseCapture).unwrap();
        text(&out)
    }

    const SHOW_CURSOR: &str = "\x1b[?25h";

    #[test]
    fn disable_then_writes_before_previous_hook() {
        let mut out = Vec::new();
        let seen_at_hook = RefCell::new(None);
        // The previous hook runs after the write: the sink has the sequence.
        disable_then(|| *seen_at_hook.borrow_mut() = Some(0), &mut out);
        assert_eq!(text(&out), format!("{}{SHOW_CURSOR}", disable_text()));
        assert!(text(&out).contains("?1006l") && text(&out).contains("?1000l"));
        assert_eq!(*seen_at_hook.borrow(), Some(0), "the previous hook ran");
    }

    #[test]
    fn disable_then_orders_the_write_before_the_hook() {
        let log = RefCell::new(Vec::new());
        struct Sink<'a>(&'a RefCell<Vec<String>>);
        impl Write for Sink<'_> {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.borrow_mut().push("write".to_owned());
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        disable_then(|| log.borrow_mut().push("hook".to_owned()), &mut Sink(&log));
        let log = log.into_inner();
        assert_eq!(log.last().map(String::as_str), Some("hook"));
        assert!(log.iter().take(log.len() - 1).all(|e| e == "write"));
        assert!(log.len() >= 2);
    }

    #[test]
    fn disable_then_shows_the_cursor_and_runs_previous_when_the_write_fails() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let ran = RefCell::new(false);
        disable_then(|| *ran.borrow_mut() = true, &mut Broken);
        assert!(*ran.borrow(), "the previous hook ran after a failed write");
    }

    #[test]
    fn set_flags_pushes_the_four_flags_once_and_pops_once() {
        let state = AtomicBool::new(false);
        let mut out = Vec::new();
        set_flags(&mut out, &state, false).unwrap();
        assert!(out.is_empty(), "nothing to pop");
        set_flags(&mut out, &state, true).unwrap();
        assert_eq!(text(&out), "\x1b[>15u\x1b[?1004h");
        out.clear();
        set_flags(&mut out, &state, true).unwrap();
        assert!(out.is_empty(), "idempotent");
        set_flags(&mut out, &state, false).unwrap();
        assert_eq!(text(&out), "\x1b[<1u\x1b[?1004l");
        assert!(!state.load(Ordering::SeqCst));
    }

    #[test]
    fn set_mouse_edge_writes_enable_disable() {
        let mut out = Vec::new();
        let mut state = false;
        set_capture(&mut out, &mut state, false).unwrap();
        assert!(out.is_empty(), "no edge, no write");
        set_capture(&mut out, &mut state, true).unwrap();
        assert!(state);
        let enabled = text(&out);
        assert!(enabled.contains("?1000h") && enabled.contains("?1006h"));
        out.clear();
        set_capture(&mut out, &mut state, true).unwrap();
        assert!(out.is_empty(), "idempotent");
        set_capture(&mut out, &mut state, false).unwrap();
        assert!(!state);
        assert_eq!(text(&out), disable_text());
    }
}
