//! Read-only data a frontend needs to draw one frame (PLAN.md 6.1). Geometry
//! is in model units (ticks, semitones, dB); renderers never read the project.

use crate::auto_marks::AutoMark;
use crate::geom::CellRect;
use crate::geom_picker::{PickerGeom, PickerShape};
use engine::StreamErrorCode;
use project::ids::synth::ModField;
use project::timing::{PPQ, Tick};

use crate::action::Action;
use crate::channel_view::ChannelView;
use crate::keymap::{Mode, Scope};
use crate::mixer_editor_view::InsertEditorView;
use crate::mixer_view::MixerView;
use crate::view_arr::ArrangementView;
use crate::view_roll::RollView;
use project::patch_param::Section as ParamSection;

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
        /// The master fader in dB (from the project; at or below
        /// `FADER_MIN_DB` it is silent and shown as `-inf`).
        fader_db: f32,
        /// Displayed peak in dBFS after ballistics, `METER_FLOOR_DB` when silent.
        peak_db: f32,
        /// The peak-hold tick in dBFS: at or above `peak_db`, held 1.5 s, then
        /// falling at 20 dB/s.
        peak_hold_db: f32,
        /// The left and right master peaks in dBFS after ballistics;
        /// `peak_db` is the louder of the two.
        master_peak_l_db: f32,
        master_peak_r_db: f32,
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
    /// A take is running, count-in included.
    pub recording: bool,
    /// Beats left of the count-in, if one is running.
    pub count_in: Option<i64>,
    /// The metronome clicks whenever the transport runs.
    pub click: bool,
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
    /// The snap of the screen being edited, e.g. `1/16`.
    pub snap_label: &'static str,
    /// Whether the view pages to the playhead while playing.
    pub follow: bool,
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

/// The patch picker overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerView {
    /// What the picker chooses: `Patch`, `Sound`, `Insert`, `Send`, `Key` or
    /// `Param`, among others.
    pub title: &'static str,
    pub items: Vec<String>,
    /// A dimmer text at the right of each item; mostly empty.
    pub details: Vec<String>,
    pub selected: usize,
}

impl PickerView {
    /// Where it lies on a terminal of `area`.
    #[must_use]
    pub fn geom(&self, area: CellRect) -> PickerGeom {
        let shape = PickerShape {
            items: self.items.len(),
            selected: self.selected,
            details: self.details.iter().any(|d| !d.is_empty()),
        };
        PickerGeom::new(area, shape)
    }
}

/// An overlay that asks something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    pub title: String,
    /// A line may be longer than the overlay is wide.
    pub lines: Vec<String>,
    /// The keys that answer.
    pub keys: &'static str,
}

/// What stands around the text of the command line when it is a name to type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptView {
    /// Before the text, in place of the `:`.
    pub label: &'static str,
    /// After the text: the keys, or why the text was refused.
    pub hint: String,
    pub refused: bool,
}

/// One row of the Instrument screen's list: a section header or a parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamRowView {
    pub section: ParamSection,
    /// The section name for a header, else the parameter name (oscillator
    /// rows start with `Osc N`).
    pub label: String,
    /// The value with its unit, e.g. `1500 Hz`; empty for a header.
    pub value_text: String,
    /// Where the value lies in its range, 0..=1.
    pub fill: f32,
    pub is_default: bool,
    pub header: bool,
    /// The track has a lane of this parameter.
    pub mark: Option<AutoMark>,
}

/// A line to plot: `points` in 0..=1 (left to right, evenly spaced) and
/// `marks`, x positions in 0..=1 of vertical markers. Model units, no glyphs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve {
    pub points: Vec<f32>,
    pub marks: Vec<f32>,
}

/// The pages of the Instrument screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstPage {
    /// The parameter list and the plots.
    #[default]
    Sound,
    /// The table of the mod slots.
    Mod,
    /// The effects of the sound's channel.
    Channel,
}

impl InstPage {
    /// Every page, in the order of their names.
    pub const ALL: [Self; 3] = [Self::Sound, Self::Mod, Self::Channel];
}

/// One cell of the Mod page's table: a field of a mod slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModCell {
    /// 0..=7.
    pub slot: u8,
    pub field: ModField,
}

impl Default for ModCell {
    fn default() -> Self {
        Self {
            slot: 0,
            field: ModField::From,
        }
    }
}

/// One mod slot as the table shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModSlotView {
    /// The text of each cell, in the order of [`ModField::ALL`].
    pub cells: [String; 4],
    /// Whether each cell is off its default.
    pub changed: [bool; 4],
    /// Where the amount lies in its range, 0..=1.
    pub fill: f32,
    /// The track has a lane of the amount.
    pub mark: Option<AutoMark>,
}

/// The Mod page.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixView {
    pub slots: Vec<ModSlotView>,
    pub selected: ModCell,
    /// What the selected slot does, as a sentence.
    pub sentence: String,
    /// Why the selected slot is not heard, if something it names is dead.
    pub reason: Option<String>,
    /// The fixed routings that are on, one line each; `None` for a sound that
    /// has none to set.
    pub always_on: Option<Vec<String>>,
}

/// The Instrument screen (built only while it is shown).
#[derive(Debug, Clone, PartialEq)]
pub struct InstrumentView {
    /// The page shown.
    pub page: InstPage,
    pub patch_name: String,
    /// The edited track (the one the edited pattern's clip sits on); empty if none.
    pub track_name: String,
    /// Section headers and parameters, in display order.
    pub rows: Vec<ParamRowView>,
    /// Index into `rows` of the selected parameter (never a header).
    pub selected: usize,
    /// Index into `rows` of the first row shown.
    pub first: usize,
    /// While typing a value: the prompt and the text so far, e.g.
    /// `Cutoff (Hz)> 1500`.
    pub entry: Option<String>,
    /// The pitch sounding on the edited track from an audition, if any.
    pub audition: Option<u8>,
    /// The audition's gate in ms (`:gate`).
    pub gate_ms: u32,
    /// Amplitude and filter envelope on a log time axis from 1 ms.
    pub env_amp: Curve,
    pub env_filter: Curve,
    /// The mod envelope; empty while no mod slot reads it and none of its
    /// rows is selected.
    pub env_mod: Curve,
    /// Filter magnitude over 20 Hz..20 kHz on a log axis, -36..+18 dB; the mark
    /// is the cutoff.
    pub filter: Curve,
    /// One cycle of the selected oscillator's naive (not band-limited) shape.
    pub wave: Curve,
    /// How many tracks use the patch; more than 1 means edits change them all.
    pub shared_by_tracks: usize,
    /// On a drum track, the pad the rows belong to (`patch_name` is its name).
    pub pad: Option<PadHeader>,
    /// `muted` and the number of effects of the sound's channel, shown after
    /// its name on both pages.
    pub marks: Vec<String>,
    /// The sound's channel differs from the default.
    pub channel_changed: bool,
    /// The Mod page, while it is shown; `rows` is then empty.
    pub matrix: Option<MatrixView>,
    /// The Channel page, while it is shown; `rows` is then empty.
    pub channel: Option<ChannelView>,
    /// The open effect editor of the Channel page, drawn over the plots.
    pub editor: Option<InsertEditorView>,
}

/// The drum pad the Instrument screen edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadHeader {
    /// The note that triggers the pad.
    pub note: u8,
    /// Which pad it is, counted from 1 at the lowest note.
    pub number: usize,
    pub pads: usize,
    pub kit_name: String,
}

/// One line of the help overlay: all chords of one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpEntry {
    /// Chords joined with `/`, e.g. `h/left`.
    pub chords: String,
    pub action: Action,
    pub description: &'static str,
}

impl HelpEntry {
    /// The chords as they are drawn, `shift-left` as `S-\u{2190}` and
    /// `backspace` as `bksp`: the long names would squeeze the descriptions of
    /// the whole group.
    #[must_use]
    pub fn short_chords(&self) -> String {
        self.chords
            .replace("shift-left", "S-\u{2190}")
            .replace("shift-right", "S-\u{2192}")
            .replace("shift-up", "S-\u{2191}")
            .replace("shift-down", "S-\u{2193}")
            .replace("backspace", "bksp")
            .replace("delete", "del")
    }
}

/// The help overlay's bindings of one scope in one mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpGroup {
    pub scope: Scope,
    /// `Normal` or `Visual`.
    pub mode: Mode,
    pub entries: Vec<HelpEntry>,
}

impl HelpGroup {
    /// The heading: the scope in words, and the mode unless it is Normal.
    #[must_use]
    pub fn title(&self) -> String {
        let scope = self.scope.name().replace('_', " ");
        match self.mode {
            Mode::Normal => scope,
            mode => format!("{scope} ({})", mode.name()),
        }
    }

    /// The cells the group's longest line takes uncut: a space, the chords
    /// padded to the longest, a space and the description.
    #[must_use]
    pub fn width(&self) -> usize {
        let chords = widest(self.entries.iter().map(HelpEntry::short_chords));
        let descriptions = widest(self.entries.iter().map(|e| e.description));
        (chords + descriptions + 2).max(self.title().chars().count())
    }
}

/// The length of the longest of `texts`.
fn widest(texts: impl Iterator<Item = impl AsRef<str>>) -> usize {
    texts
        .map(|text| text.as_ref().chars().count())
        .max()
        .unwrap_or(0)
}

/// The open page of the help overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpView {
    /// The page's name.
    pub page: &'static str,
    /// Which page it is, counted from 1.
    pub number: usize,
    pub pages: usize,
    /// The lines in each column the page flows over, from the left.
    pub columns: Vec<usize>,
    /// Rows scrolled past, at most `total - rows`.
    pub first: usize,
    /// Rows the frontend shows.
    pub rows: usize,
    /// Rows of the whole page: those of its tallest column.
    pub total: usize,
    /// The keys of the overlay, for its title.
    pub keys: String,
    /// The page's lines: a heading per group, then its entries.
    pub groups: Vec<HelpGroup>,
}

impl HelpView {
    /// `Help: pattern (3/12)  row 1-26 of 44  tab:page j/k:scroll esc:close`.
    #[must_use]
    pub fn title(&self) -> String {
        format!(
            "Help: {} ({}/{})  row {}-{} of {}  {}",
            self.page,
            self.number,
            self.pages,
            self.first + 1,
            self.total.min(self.first + self.rows),
            self.total,
            self.keys
        )
    }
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
    /// A MIDI keyboard is connected and in use.
    pub midi: bool,
    pub roll: RollView,
    /// `Some` only while the Arrangement screen is shown.
    pub arrangement: Option<ArrangementView>,
    /// Name of the edited track's patch (empty if there is none).
    pub patch_name: String,
    /// The name of the edited track's drum kit; `None` on a synth track.
    pub kit_name: Option<String>,
    /// `Some` only while the Instrument screen is shown.
    pub instrument: Option<InstrumentView>,
    /// `Some` only while the Mixer screen is shown.
    pub mixer: Option<MixerView>,
    pub picker: Option<PickerView>,
    pub help: Option<HelpView>,
    /// The question about unsaved changes, or before a file is replaced or
    /// deleted.
    pub question: Option<QuestionView>,
    /// `Some` while the command line asks for a name.
    pub prompt: Option<PromptView>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(tick: Tick, ms: i64) -> TransportView {
        TransportView {
            playing: false,
            recording: false,
            count_in: None,
            click: false,
            playhead_tick: tick,
            position_ms: ms,
            bpm: 120.0,
            time_signature: (4, 4),
            loop_region: Some((3840, 7680)),
            loops_wrapped: 0,
            snap_label: "1/16",
            follow: true,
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
