//! The app's own folders in the user's home, by the XDG base directory
//! specification.

use std::ffi::OsString;
use std::path::PathBuf;

/// For recovery files: `$XDG_STATE_HOME/synth`, else
/// `$HOME/.local/state/synth`.
pub fn state() -> Option<PathBuf> {
    app_dir(var("XDG_STATE_HOME"), var("HOME"), ".local/state")
}

/// For what the user keeps: `$XDG_CONFIG_HOME/synth`, else
/// `$HOME/.config/synth`.
pub fn config() -> Option<PathBuf> {
    app_dir(var("XDG_CONFIG_HOME"), var("HOME"), ".config")
}

fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// `synth` in `xdg`, else in `home`'s folder `fallback`. A relative path
/// counts as unset, as the specification says.
fn app_dir(xdg: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|d| d.is_absolute());
    absolute(xdg)
        .or_else(|| Some(absolute(home)?.join(fallback)))
        .map(|dir| dir.join("synth"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_follows_xdg() {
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
                app_dir(os(xdg), os(home), ".local/state"),
                dir.map(PathBuf::from),
                "{xdg:?} {home:?}"
            );
        }
    }
}
