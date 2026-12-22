//! Who listens to a track: the lookup the UI uses to clear sidechain keys
//! before it deletes a key source (a track in use as a source cannot be
//! removed, see `Edit::RemoveTrack`).

use crate::edit::Edit;
use crate::ids::{StripId, TrackId};
use crate::model::Project;

impl Project {
    /// Every insert whose sidechain key is `id`, as `(strip, insert index)`:
    /// tracks in order, then returns, then the master.
    #[must_use]
    pub fn sidechain_users(&self, id: TrackId) -> Vec<(StripId, usize)> {
        let keyed = |inserts: &[crate::model::InsertModel], strip: StripId| {
            inserts
                .iter()
                .enumerate()
                .filter(|(_, i)| i.sidechain.is_some_and(|s| s.track == id))
                .map(|(index, _)| (strip, index))
                .collect::<Vec<_>>()
        };
        let tracks = self
            .tracks
            .iter()
            .flat_map(|t| keyed(&t.strip.inserts, StripId::Track(t.id)));
        let returns = self
            .mixer
            .returns
            .iter()
            .flat_map(|r| keyed(&r.strip.inserts, StripId::Return(r.id)));
        tracks
            .chain(returns)
            .chain(keyed(&self.mixer.master.inserts, StripId::Master))
            .collect()
    }

    /// The edit that deletes track `id`, and how many sidechain keys it
    /// clears. A track that keys other inserts cannot be removed alone, so
    /// those keys are cleared first in the same `Group`: one undo step
    /// restores the track and every key (and its tap).
    #[must_use]
    pub fn delete_track_edit(&self, id: TrackId) -> (Edit, usize) {
        let users = self.sidechain_users(id);
        if users.is_empty() {
            return (Edit::RemoveTrack { id }, 0);
        }
        let cleared = users.len();
        let mut edits: Vec<Edit> = users
            .into_iter()
            .map(|(target, index)| Edit::SetInsertSidechain {
                target,
                index,
                sidechain: None,
            })
            .collect();
        edits.push(Edit::RemoveTrack { id });
        (Edit::Group(edits), cleared)
    }
}

#[cfg(test)]
mod tests {
    use crate::ids::{ReturnId, StripId, TrackId};
    use crate::model::{EffectKind, InsertModel, Project, ReturnModel, SidechainModel, Track};

    fn keyed(source: u32) -> InsertModel {
        InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: TrackId(source),
                ..SidechainModel::default()
            }),
            ..InsertModel::default()
        }
    }

    #[test]
    fn lists_tracks_then_returns_then_master_in_insert_order() {
        let mut p = Project::default();
        for id in [1, 2] {
            p.tracks.push(Track {
                id: TrackId(id),
                ..Track::default()
            });
        }
        p.tracks[1].strip.inserts = vec![InsertModel::default(), keyed(1), keyed(1)];
        p.tracks[0].strip.inserts = vec![keyed(2)];
        p.mixer.returns.push(ReturnModel {
            id: ReturnId(7),
            ..ReturnModel::default()
        });
        p.mixer.returns[0].strip.inserts = vec![keyed(1)];
        p.mixer.master.inserts = vec![keyed(1), keyed(2)];
        assert_eq!(
            p.sidechain_users(TrackId(1)),
            vec![
                (StripId::Track(TrackId(2)), 1),
                (StripId::Track(TrackId(2)), 2),
                (StripId::Return(ReturnId(7)), 0),
                (StripId::Master, 0),
            ]
        );
        assert!(p.sidechain_users(TrackId(9)).is_empty());
    }
}
