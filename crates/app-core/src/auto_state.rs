//! The automation panel's UI-only state (never saved): whether it is open and
//! has the keys, the selected lane and its own snap.

use project::automation::LaneTarget;
use project::ids::TrackId;

use crate::snap::DEFAULT_SNAP_INDEX;

/// Whether the panel is shown, and who has the keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AutoPanel {
    #[default]
    Closed,
    /// Open, with the keys.
    Focused,
    /// Open while the clips have the keys: it follows the track cursor.
    Open,
}

#[derive(Debug)]
pub(crate) struct AutoUi {
    pub panel: AutoPanel,
    /// The lane last picked and its track. Where the track has no such lane,
    /// the first one is selected.
    pub selected: Option<(TrackId, LaneTarget)>,
    /// Index into [`crate::SNAPS`], the panel's own snap.
    pub snap_index: usize,
}

impl Default for AutoUi {
    fn default() -> Self {
        Self {
            panel: AutoPanel::Closed,
            selected: None,
            snap_index: DEFAULT_SNAP_INDEX,
        }
    }
}
