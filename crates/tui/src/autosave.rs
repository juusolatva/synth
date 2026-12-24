//! What the terminal frontend tells app-core about autosave, from the
//! environment.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use app_core::AutosaveConfig;

/// How long after a change its recovery file is written.
const DELAY_MS: u64 = 10_000;
/// How long leaving waits for the last write. Shorter than the exit watchdog,
/// which must not end the process before the terminal is restored.
pub const LAST_WRITE_TIMEOUT: Duration = Duration::from_secs(1);

pub fn config() -> AutosaveConfig {
    AutosaveConfig {
        state_dir: state_dir(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME")),
        delay_ms: smoke_delay_ms().unwrap_or(DELAY_MS),
    }
}

/// `$XDG_STATE_HOME/synth`, else `$HOME/.local/state/synth`. A relative path
/// counts as unset, as the XDG specification says.
fn state_dir(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|d| d.is_absolute());
    absolute(xdg)
        .or_else(|| Some(absolute(home)?.join(".local/state")))
        .map(|dir| dir.join("synth"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_directory_follows_xdg() {
        let cases = [
            (Some("/x"), Some("/h"), Some("/x/synth")),
            (Some("x"), Some("/h"), Some("/h/.local/state/synth")),
            (Some(""), Some("/h"), Some("/h/.local/state/synth")),
            (None, Some("/h"), Some("/h/.local/state/synth")),
            (Some("/x"), None, Some("/x/synth")),
            (None, Some(""), None),
            (None, None, None),
        ];
        for (xdg, home, dir) in cases {
            let os = |s: Option<&str>| s.map(OsString::from);
            assert_eq!(
                state_dir(os(xdg), os(home)),
                dir.map(PathBuf::from),
                "{xdg:?} {home:?}"
            );
        }
    }
}
