//! Read-only data a frontend needs to draw one frame (PLAN.md 6.1). Geometry
//! is in model units (ticks, semitones, dB); renderers never read the project.

use engine::StreamErrorCode;
use project::timing::{PPQ, Tick};

use crate::action::Action;
use crate::keymap::{Mode, Scope};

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

    /// The keymap scope of this screen.
    #[must_use]
    pub const fn scope(self) -> Scope {
        match self {
            Self::Arrangement => Scope::Arrangement,
            Self::Pattern => Scope::Pattern,
            Self::Instrument => Scope::Instrument,
            Self::Mixer => Scope::Mixer,
        }
    }
}

/// Audio state as the UI sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioView {
    Disabled,
    Failed(String),
    Running {
        device: String,
        fader_db: f32,
        /// Displayed peak in dBFS after ballistics, `METER_FLOOR_DB` when silent.
        peak_db: f32,
        /// Load as a fraction of the callback time (1.0 is 100 %).
        cpu: f32,
        xruns: u32,
        stream_error: Option<StreamErrorCode>,
    },
    /// The stream was lost and is being reopened.
    Recovering {
        /// Why, for example `DeviceNotAvailable` or `stalled`.
        reason: String,
        /// Failed attempts so far in this recovery.
        failures: u32,
        retry_in_ms: u64,
        /// The error of the last failed attempt, bounded in length.
        last_error: Option<String>,
    },
}

/// `(bar, beat, tick within the beat)`, all counted from 1, 1 and 0, for `tick`
/// in a `sig` time signature. Negative ticks (a count-in) count as 1.1.0.
#[must_use]
pub fn bar_beat_tick(tick: Tick, sig: (u8, u8)) -> (i64, i64, i64) {
    let tick = tick.max(0);
    let beat_len = PPQ * 4 / i64::from(sig.1.max(1));
    let bar_len = beat_len * i64::from(sig.0.max(1));
    (
        tick / bar_len + 1,
        tick % bar_len / beat_len + 1,
        tick % beat_len,
    )
}

/// Transport state for the transport bar.
#[derive(Debug, Clone, PartialEq)]
pub struct TransportView {
    pub playing: bool,
    pub playhead_tick: Tick,
    /// Position in milliseconds at the song's tempo map.
    pub position_ms: i64,
    /// The tempo at the playhead.
    pub bpm: f32,
    pub time_signature: (u8, u8),
    /// The loop in ticks, `None` when off.
    pub loop_region: Option<(Tick, Tick)>,
    /// Loop wraps since playback last started.
    pub loops_wrapped: u32,
}

impl TransportView {
    /// `bar.beat.tick` of the playhead, e.g. `002.03.120`.
    #[must_use]
    pub fn position_bbt(&self) -> String {
        let (bar, beat, tick) = bar_beat_tick(self.playhead_tick, self.time_signature);
        format!("{bar:03}.{beat:02}.{tick:03}")
    }

    /// `mm:ss.t` of the playhead.
    #[must_use]
    pub fn position_time(&self) -> String {
        let ms = self.position_ms.max(0);
        format!("{:02}:{:02}.{}", ms / 60_000, ms / 1000 % 60, ms / 100 % 10)
    }

    /// `LOOP[1.1-2.1]` (bar.beat of both ends), or `LOOP off`.
    #[must_use]
    pub fn loop_label(&self) -> String {
        match self.loop_region {
            Some((start, end)) => {
                let (b0, n0, _) = bar_beat_tick(start, self.time_signature);
                let (b1, n1, _) = bar_beat_tick(end, self.time_signature);
                format!("LOOP[{b0}.{n0}-{b1}.{n1}]")
            }
            None => "LOOP off".to_owned(),
        }
    }
}

/// One note of the edited pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridNote {
    pub start: Tick,
    pub length: Tick,
    pub pitch: u8,
    pub velocity: u8,
}

/// The step grid of the Pattern screen.
#[derive(Debug, Clone, PartialEq)]
pub struct GridView {
    /// `None` when the project has no pattern.
    pub pattern_name: Option<String>,
    pub length: Tick,
    pub steps: u32,
    pub step_ticks: Tick,
    /// Steps per beat and per bar, for the separators.
    pub steps_per_beat: u32,
    pub steps_per_bar: u32,
    pub cursor_step: u32,
    pub cursor_pitch: u8,
    /// Velocity of the note under the cursor.
    pub cursor_velocity: Option<u8>,
    /// The highest pitch the view shows; the view scrolls with the cursor.
    pub pitch_top: u8,
    pub notes: Vec<GridNote>,
    /// The playhead inside the pattern (when it is inside a clip of it on the
    /// slot-0 track), in ticks from the pattern start.
    pub playhead: Option<Tick>,
}

/// The patch picker overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerView {
    pub items: Vec<String>,
    pub selected: usize,
}

/// One line of the help overlay: all chords of one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpEntry {
    /// Chords joined with `/`, e.g. `h/left`.
    pub chords: String,
    pub action: Action,
    pub description: &'static str,
}

/// The help overlay's bindings of one scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpGroup {
    pub scope: Scope,
    pub entries: Vec<HelpEntry>,
}

/// Read-only data a frontend needs to draw one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewSnapshot {
    /// Song title, the file path if any, and `*` when changed since load or save.
    pub title: String,
    pub screen: Screen,
    pub mode: Mode,
    /// The whole status line: mode, screen, cursor, message and key hints.
    pub status: String,
    /// The current status message, until it expires.
    pub status_message: Option<String>,
    /// The text after `:` while the command line is open.
    pub command_line: Option<String>,
    pub transport: TransportView,
    pub audio: AudioView,
    pub grid: GridView,
    /// Name of the slot-0 track's patch.
    pub patch_name: String,
    pub picker: Option<PickerView>,
    pub help: Option<Vec<HelpGroup>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(tick: Tick, ms: i64) -> TransportView {
        TransportView {
            playing: false,
            playhead_tick: tick,
            position_ms: ms,
            bpm: 120.0,
            time_signature: (4, 4),
            loop_region: Some((3840, 7680)),
            loops_wrapped: 0,
        }
    }

    #[test]
    fn bar_beat_tick_counts_from_one() {
        assert_eq!(bar_beat_tick(0, (4, 4)), (1, 1, 0));
        assert_eq!(bar_beat_tick(960, (4, 4)), (1, 2, 0));
        assert_eq!(bar_beat_tick(3840 + 2 * 960 + 120, (4, 4)), (2, 3, 120));
        assert_eq!(
            bar_beat_tick(2880, (6, 8)),
            (2, 1, 0),
            "6/8: 480-tick beats"
        );
        assert_eq!(bar_beat_tick(1440, (6, 8)), (1, 4, 0));
        assert_eq!(bar_beat_tick(-5, (4, 4)), (1, 1, 0));
    }

    #[test]
    fn transport_strings() {
        let t = transport(3840 + 960 + 5, 65_432);
        assert_eq!(t.position_bbt(), "002.02.005");
        assert_eq!(t.position_time(), "01:05.4");
        assert_eq!(t.loop_label(), "LOOP[2.1-3.1]");
        let off = TransportView {
            loop_region: None,
            ..t
        };
        assert_eq!(off.loop_label(), "LOOP off");
    }
}
