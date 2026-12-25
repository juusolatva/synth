//! The automation panel's UI-only state (never saved): whether it is open and
//! has the keys, the selected lane and its own snap.

use project::automation::LaneTarget;
use project::ids::TrackId;
use project::model::InsertModel;
use project::timing::Tick;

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

/// A point of a lane, by where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PointAt {
    pub track: TrackId,
    pub target: LaneTarget,
    pub tick: Tick,
}

/// The point last moved: from where, and where it is now.
#[derive(Debug, Clone)]
pub(crate) struct Moved {
    pub from: Tick,
    pub to: PointAt,
}

#[derive(Debug)]
pub(crate) struct AutoUi {
    pub panel: AutoPanel,
    /// The lane last picked and its track. Where the track has no such lane,
    /// the first one is selected.
    pub selected: Option<(TrackId, LaneTarget)>,
    /// The effects of that track while `selected` was last right.
    pub chain: Vec<InsertModel>,
    /// The lane in the top row of the list when a lane was last picked, and
    /// its track: the list scrolls from there.
    pub list_top: Option<(TrackId, usize)>,
    /// Index into [`crate::SNAPS`], the panel's own snap.
    pub snap_index: usize,
    /// Moves that go on from where the last ended are one undo step.
    pub moved: Option<Moved>,
    /// The point whose value is being typed.
    pub typing: Option<PointAt>,
}

impl Default for AutoUi {
    fn default() -> Self {
        Self {
            panel: AutoPanel::Closed,
            selected: None,
            chain: Vec::new(),
            list_top: None,
            snap_index: DEFAULT_SNAP_INDEX,
            moved: None,
            typing: None,
        }
    }
}
