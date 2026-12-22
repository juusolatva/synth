//! Termination signals as a flag the main loop polls.
//!
//! In raw mode Ctrl-c is a key, but `kill` (SIGTERM), a closed terminal
//! (SIGHUP) and an external SIGINT would end the process with the terminal
//! still raw and the engine un-faded. They set a flag instead; `run` checks it
//! every frame and takes the normal exit path (guard drop, then backend drop).

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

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

/// The flag for SIGTERM, SIGHUP and SIGINT.
pub fn register_termination() -> io::Result<StopFlag> {
    register_signals(&[SIGTERM, SIGHUP, SIGINT])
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
