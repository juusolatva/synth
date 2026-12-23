//! Termination signals as a flag the main loop polls.
//!
//! In raw mode Ctrl-c is a key, but `kill` (SIGTERM), a closed terminal
//! (SIGHUP) and an external SIGINT would end the process with the terminal
//! still raw and the engine un-faded. They set a flag instead; `run` checks it
//! every frame and takes the normal exit path (guard drop, then backend drop).
//!
//! The loop cannot always see the flag: when the terminal is gone, crossterm
//! 0.29's `event::poll` retries the end of file forever. So a watchdog thread
//! ends the process when it is still there [`EXIT_GRACE`] after the signal.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

const TERMINATION: [i32; 3] = [SIGTERM, SIGHUP, SIGINT];
/// How long the normal exit path may take after a termination signal.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// Set when the process was asked to terminate.
#[derive(Debug, Clone, Default)]
pub struct StopFlag(Arc<AtomicBool>);

impl StopFlag {
    /// Whether a registered signal has arrived.
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Registers `signals` to set the returned flag.
pub fn register_signals(signals: &[i32]) -> io::Result<StopFlag> {
    let flag = StopFlag::default();
    for signal in signals {
        signal_hook::flag::register(*signal, Arc::clone(&flag.0))?;
    }
    Ok(flag)
}

/// The flag for SIGTERM, SIGHUP and SIGINT, with the watchdog behind it.
pub fn register_termination() -> io::Result<StopFlag> {
    let flag = register_signals(&TERMINATION)?;
    spawn_watchdog()?;
    Ok(flag)
}

/// Sleeps until a termination signal, then ends the process if the normal
/// exit path has not done so within [`EXIT_GRACE`].
fn spawn_watchdog() -> io::Result<()> {
    let mut signals = Signals::new(TERMINATION)?;
    thread::Builder::new()
        .name("exit-watchdog".to_owned())
        .spawn(move || {
            if let Some(signal) = signals.forever().next() {
                thread::sleep(EXIT_GRACE);
                // No exit hooks and no terminal writes: either could block on
                // whatever the main thread is stuck in. 128 + n is the shell's
                // code for "ended by signal n".
                signal_hook::low_level::exit(128 + signal);
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use signal_hook::consts::SIGUSR1;

    use super::*;

    #[test]
    fn a_registered_signal_sets_the_flag() {
        let flag = register_signals(&[SIGUSR1]).unwrap();
        assert!(!flag.is_set());
        signal_hook::low_level::raise(SIGUSR1).unwrap();
        assert!(flag.is_set());
    }
}
