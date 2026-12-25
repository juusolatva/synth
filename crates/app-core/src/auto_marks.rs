//! The `A` beside a parameter that its track automates.

use project::automation::{LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::ids::StripId;
use project::model::Track;
use project::patch_param::PatchParamId;

use crate::app::App;
use crate::mixer_view::StripView;

/// How the lane of a marked parameter is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoMark {
    On,
    /// The lane is turned off.
    Off,
}

/// The mark of the parameter `target` of `track`, if it has a lane.
pub(crate) fn mark_of(track: &Track, target: &LaneTarget) -> Option<AutoMark> {
    let lane = track.lane(target)?;
    Some(if lane.muted {
        AutoMark::Off
    } else {
        AutoMark::On
    })
}

impl App {
    /// The mark of a parameter of the edited track's sound: the synth's, or
    /// the current pad's.
    pub(crate) fn sound_mark(&self, param: PatchParamId) -> Option<AutoMark> {
        let track = self.edited_track()?;
        let pad = self.current_pad().map(|p| p.note);
        mark_of(track, &LaneTarget::Track(TrackParam::Sound { pad, param }))
    }

    /// The track of `strip`, if it is one.
    pub(crate) fn strip_track(&self, strip: StripId) -> Option<&Track> {
        match strip {
            StripId::Track(id) => self.project.tracks.iter().find(|t| t.id == id),
            _ => None,
        }
    }

    /// Marks the fader and the pan of a track's strip.
    pub(crate) fn mark_strip(&self, view: &mut StripView) {
        let Some(track) = self.strip_track(view.id) else {
            return;
        };
        let strip = |param| mark_of(track, &LaneTarget::Track(TrackParam::Strip(param)));
        view.fader_mark = strip(StripParam::FaderDb);
        view.pan_mark = strip(StripParam::Pan);
    }
}
