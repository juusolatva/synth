//! What the terminal frontend tells app-core about autosave, from the
//! environment.

use std::time::Duration;

use app_core::AutosaveConfig;

use crate::dirs;

/// How long after a change its recovery file is written.
const DELAY_MS: u64 = 10_000;
/// How long leaving waits for the last write. Shorter than the exit watchdog,
/// which must not end the process before the terminal is restored.
pub const LAST_WRITE_TIMEOUT: Duration = Duration::from_secs(1);

pub fn config() -> AutosaveConfig {
    AutosaveConfig {
        state_dir: dirs::state(),
        delay_ms: smoke_delay_ms().unwrap_or(DELAY_MS),
    }
}

/// Debug builds only: lets a smoke test shorten the delay. Release builds
/// ignore the variable.
fn smoke_delay_ms() -> Option<u64> {
    if cfg!(debug_assertions) {
        std::env::var("SYNTH_SMOKE_AUTOSAVE_MS").ok()?.parse().ok()
    } else {
        None
    }
}
