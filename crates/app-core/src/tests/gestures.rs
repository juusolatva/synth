//! The keyboard parity table of the pointer gestures (M12b, PLAN.md 6.7):
//! one row per gesture with the keys that reach the same state. The match in
//! [`gesture_of`] has no wildcard, so a new drag kind does not compile
//! until it has a row here.

use crate::drag::DragKind;

/// One row of the spec's gesture tables (PR A; the Pattern's and the
/// Instrument's arrive with their stages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    MixerSelectStrip,
    MixerFader,
    MixerPan,
    ArrCursor,
    ArrSelectTrack,
    ArrClipMove,
    ArrClipResize,
    ArrRulerSeek,
    ArrLoopMarker,
    #[cfg(test)]
    Probe,
}

impl Gesture {
    const ALL: [Self; 10] = [
        Self::MixerSelectStrip,
        Self::MixerFader,
        Self::MixerPan,
        Self::ArrCursor,
        Self::ArrSelectTrack,
        Self::ArrClipMove,
        Self::ArrClipResize,
        Self::ArrRulerSeek,
        Self::ArrLoopMarker,
        Self::Probe,
    ];

    /// Whether the gesture only selects (history depth stays as it was).
    fn selects_only(self) -> bool {
        matches!(
            self,
            Self::MixerSelectStrip | Self::ArrCursor | Self::ArrSelectTrack | Self::ArrRulerSeek
        )
    }
}

/// The gesture and the key sequence that reaches the same state.
const GESTURES: &[(Gesture, &str)] = &[
    (Gesture::MixerSelectStrip, "h / l"),
    (Gesture::MixerFader, "j / k"),
    (Gesture::MixerPan, "H / L"),
    (Gesture::ArrCursor, "h j k l"),
    (Gesture::ArrSelectTrack, "j / k"),
    (Gesture::ArrClipMove, "< > K J"),
    (Gesture::ArrClipResize, "+ / -"),
    (Gesture::ArrRulerSeek, "g"),
    (Gesture::ArrLoopMarker, "[ / ]"),
    (Gesture::Probe, "(test gesture)"),
];

/// The gesture a drag kind is. No wildcard: see the module docs.
fn gesture_of(kind: &DragKind) -> Gesture {
    match kind {
        DragKind::Fader(_) => Gesture::MixerFader,
        DragKind::Pan(_) => Gesture::MixerPan,
        DragKind::ClipMove(_) => Gesture::ArrClipMove,
        DragKind::ClipResize(_) => Gesture::ArrClipResize,
        DragKind::LoopMarker(_) => Gesture::ArrLoopMarker,
        DragKind::Probe => Gesture::Probe,
    }
}

#[test]
fn gestures_table_exhaustive() {
    for gesture in Gesture::ALL {
        let rows: Vec<_> = GESTURES.iter().filter(|(g, _)| *g == gesture).collect();
        assert_eq!(rows.len(), 1, "{gesture:?} has exactly one row");
        assert!(!rows[0].1.is_empty());
    }
    assert_eq!(GESTURES.len(), Gesture::ALL.len());
    let drags = [DragKind::Probe];
    for kind in &drags {
        assert!(!gesture_of(kind).selects_only(), "{kind:?} edits");
    }
    let selecting: Vec<_> = Gesture::ALL.iter().filter(|g| g.selects_only()).collect();
    assert_eq!(selecting.len(), 4);
}
