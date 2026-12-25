//! The panel's selected lane follows its effect. The lane of an effect is found
//! by the effect's place in the chain, which moving, adding or removing an
//! effect changes, also by undo and redo.

use project::automation::LaneTarget;
use project::ids::{StripId, TrackId};
use project::model::InsertModel;

use crate::app::App;

/// How many effects `before` and `after` share at the front, and then at the
/// back.
fn common_ends(before: &[InsertModel], after: &[InsertModel]) -> (usize, usize) {
    let same = |(a, b): &(&InsertModel, &InsertModel)| a == b;
    let head = before.iter().zip(after).take_while(same).count();
    let rest = before.len().min(after.len()) - head;
    let ends = before.iter().rev().zip(after.iter().rev());
    (head, ends.take(rest).take_while(same).count())
}

/// Where the effect at `at` of `old` is in `new`, if the first effect went to
/// the end or the last one to the front.
fn place_moved(old: &[InsertModel], new: &[InsertModel], at: usize) -> Option<usize> {
    let count = old.len();
    let place = |from: usize, by: usize| (from + by) % count;
    let moved = |by: &usize| (0..count).all(|i| new.get(place(i, *by)) == Some(&old[i]));
    let by = [count - 1, 1].into_iter().find(moved)?;
    Some(place(at, by))
}

/// Where the effect at `index` of `before` is in `after`, one step of the
/// history later. `None` if it is gone.
fn place_after(before: &[InsertModel], after: &[InsertModel], index: usize) -> Option<usize> {
    let (head, tail) = common_ends(before, after);
    let (old_end, new_end) = (before.len() - tail, after.len() - tail);
    if index < head {
        return Some(index);
    }
    if index >= old_end {
        return Some(index - old_end + new_end);
    }
    // The effect is in the part that changed.
    if new_end == head {
        return None;
    }
    let at = index - head;
    let moved = place_moved(&before[head..old_end], &after[head..new_end], at);
    // Without a move, a parameter or a lane of an effect changed.
    Some(moved.map_or(index, |at| head + at))
}

impl App {
    /// Selects the lane of `target` on the track `id`.
    pub(crate) fn auto_select(&mut self, id: TrackId, target: LaneTarget) {
        self.ui.auto.chain = self.strip_inserts(StripId::Track(id)).to_vec();
        self.ui.auto.selected = Some((id, target));
    }

    /// After the project changed: the selected lane of an effect is still that
    /// effect's. If the effect is gone, no lane is selected.
    pub(crate) fn auto_follow_effect(&mut self) {
        let Some((id, LaneTarget::Insert { index, key })) = self.ui.auto.selected.clone() else {
            return;
        };
        let Some(track) = self.project.tracks.iter().find(|t| t.id == id) else {
            return;
        };
        let place = place_after(&self.ui.auto.chain, &track.strip.inserts, index);
        self.ui.auto.chain.clone_from(&track.strip.inserts);
        self.ui.auto.selected = place.map(|index| (id, LaneTarget::Insert { index, key }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::model::EffectKind;

    /// Chains of four, the last with two effects that are the same.
    fn chains() -> [Vec<InsertModel>; 2] {
        let of = |kinds: [EffectKind; 4]| {
            let insert = |kind| InsertModel {
                kind,
                ..InsertModel::default()
            };
            kinds.map(insert).to_vec()
        };
        use EffectKind::{Compressor, Delay, Filter, Reverb};
        [
            of([Filter, Delay, Reverb, Compressor]),
            of([Filter, Filter, Delay, Reverb]),
        ]
    }

    #[test]
    fn an_effect_is_found_after_every_move() {
        for before in chains() {
            for (from, to) in (0..4).flat_map(|from| (0..4).map(move |to| (from, to))) {
                let mut after = before.clone();
                let moved = after.remove(from);
                after.insert(to, moved);
                for (index, effect) in before.iter().enumerate() {
                    let place = place_after(&before, &after, index).expect("still there");
                    assert_eq!(&after[place], effect, "{from} to {to}: {index}");
                }
            }
        }
    }

    #[test]
    fn an_effect_is_found_after_one_is_added_or_removed() {
        let [chain, _] = chains();
        for at in 0..chain.len() {
            let mut less = chain.clone();
            less.remove(at);
            for index in 0..chain.len() {
                let place = place_after(&chain, &less, index);
                let expected = less.iter().position(|e| *e == chain[index]);
                assert_eq!(place, expected, "removed {at}: {index}");
            }
            for index in 0..less.len() {
                let place = place_after(&less, &chain, index);
                let expected = chain.iter().position(|e| *e == less[index]);
                assert_eq!(place, expected, "added {at}: {index}");
            }
        }
    }

    #[test]
    fn a_changed_effect_keeps_its_place() {
        for before in chains() {
            for at in 0..before.len() {
                let mut after = before.clone();
                after[at].bypass = true;
                for index in 0..before.len() {
                    assert_eq!(place_after(&before, &after, index), Some(index));
                }
            }
        }
    }
}
