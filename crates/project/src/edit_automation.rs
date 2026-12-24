//! `Edit::SetLane` (PLAN.md 4.4), and what the other edits need to know about
//! automation lanes.

use std::collections::{BTreeMap, BTreeSet};

use crate::automation::{
    AutoLane, BYPASS_KEY, LaneTarget, MAX_LANES_PER_TRACK, check_track_lanes, lane_problem,
    param_info, settle_values,
};
use crate::dirty::Dirty;
use crate::edit::{Applied, Edit, EditError, problems_to_result, track_dirty};
use crate::ids::{StripId, TrackId};
use crate::model::{InsertModel, Project, Track};

/// The lane as it is stored: refused if it breaks a rule, its values clamped.
fn checked_lane(
    track: &Track,
    target: &LaneTarget,
    mut lane: AutoLane,
) -> Result<AutoLane, EditError> {
    if let Some(problem) = lane_problem(&lane) {
        return Err(EditError::Invalid(problem.to_string()));
    }
    let param = match target {
        LaneTarget::Track(_) => param_info(target, None),
        LaneTarget::Insert { index, .. } => {
            param_info(target, track.strip.inserts.get(*index).map(|i| i.kind))
        }
    };
    // An insert lane with a key its effect does not have is kept and drives
    // nothing, as such a parameter is (and an undo must restore one).
    if param.is_none() && matches!(target, LaneTarget::Track(_)) {
        return Err(EditError::Invalid(
            "this parameter cannot be automated".to_string(),
        ));
    }
    if track.lane(target).is_none() && track.lane_count() >= MAX_LANES_PER_TRACK {
        return Err(EditError::Invalid(format!(
            "at most {MAX_LANES_PER_TRACK} lanes per track"
        )));
    }
    settle_values(&mut lane, param);
    Ok(lane)
}

fn put<K: Ord>(
    lanes: &mut BTreeMap<K, AutoLane>,
    key: K,
    lane: Option<AutoLane>,
) -> Option<AutoLane> {
    match lane {
        Some(lane) => lanes.insert(key, lane),
        None => lanes.remove(&key),
    }
}

impl Project {
    pub(crate) fn set_lane(
        &mut self,
        id: TrackId,
        target: LaneTarget,
        lane: Option<AutoLane>,
    ) -> Applied {
        let ti = self.track_index(id)?;
        let track = &self.tracks[ti];
        if let LaneTarget::Insert { index, .. } = &target
            && *index >= track.strip.inserts.len()
        {
            return Err(EditError::Missing(format!("insert {index}")));
        }
        let lane = match lane {
            Some(lane) => Some(checked_lane(track, &target, lane)?),
            None => None,
        };
        let send = match &target {
            LaneTarget::Track(param) => param.send().filter(|_| lane.is_some()),
            LaneTarget::Insert { .. } => None,
        };
        let track = &mut self.tracks[ti];
        let old = match &target {
            LaneTarget::Track(param) => put(&mut track.automation, *param, lane),
            LaneTarget::Insert { index, key } => {
                let lanes = &mut track.strip.inserts[*index].automation;
                put(lanes, key.clone(), lane)
            }
        };
        if let Some(ret) = send {
            self.bump_id(ret.0);
        }
        let inverse = Edit::SetLane {
            track: id,
            target,
            lane: old,
        };
        let dirty = Dirty {
            lanes: true,
            ..track_dirty(id)
        };
        Ok((inverse, dirty))
    }

    /// Checks the lanes an insert brings to `target`. Only a track takes any.
    pub(crate) fn check_new_insert_lanes(
        &self,
        target: StripId,
        insert: &InsertModel,
    ) -> Result<(), EditError> {
        if insert.automation.is_empty() {
            return Ok(());
        }
        let StripId::Track(id) = target else {
            return Err(EditError::Invalid(format!(
                "only a track's inserts take automation (\"{BYPASS_KEY}\" too)"
            )));
        };
        let track = &self.tracks[self.track_index(id)?];
        let mut inserts = track.strip.inserts.clone();
        inserts.push(insert.clone());
        let mut problems = Vec::new();
        let owner = format!("track \"{}\"", track.name);
        check_track_lanes(&owner, (&track.automation, &inserts), &mut problems);
        problems_to_result(problems)
    }

    pub(crate) fn tracks_with_lanes(&self) -> BTreeSet<TrackId> {
        self.tracks
            .iter()
            .filter(|t| t.has_lanes())
            .map(|t| t.id)
            .collect()
    }

    /// Runs an edit that can move what a lane's address is made of (an insert
    /// position, a send, a return's slot), and marks every track that has
    /// lanes before or after it, so they are compiled again.
    pub(crate) fn marking_lanes(&mut self, edit: impl FnOnce(&mut Self) -> Applied) -> Applied {
        let before = self.tracks_with_lanes();
        let (inverse, mut dirty) = edit(self)?;
        dirty.tracks.extend(before);
        dirty.tracks.extend(self.tracks_with_lanes());
        Ok((inverse, dirty))
    }
}
