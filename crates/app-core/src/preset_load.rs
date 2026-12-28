//! Loading a preset onto the edited sound (PLAN.md 6.4, M17b): its patch, and
//! the effects of the sound's instrument channel, as one undo step. Or the
//! effects alone, from a chain of the user's (M17d).

use project::edit::Edit;
use project::ids::{PatchId, StripId};
use project::model::InsertModel;
use project::patch::{Chain, PatchSpec, Preset, same_chain};

use crate::app::App;

/// What loading a preset does to the effects of the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChainChange {
    /// Neither has effects.
    Nothing,
    /// The preset's effects go on a channel without the user's own.
    Added,
    /// The preset's effects take the place of the user's own.
    Replaced,
    /// An untouched preset chain goes with the preset that brought it.
    Removed,
    /// The user's own effects stay: the preset has none.
    Kept,
    /// The user's own effects go: the sound was saved without any.
    Cleared,
}

/// Who made a preset. A sound the user saved is loaded as a whole, so one
/// without effects takes away what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Factory,
    User,
}

/// Decides between the `current` chain of the channel and the chain `new` of
/// the preset. `presets` are the chains that presets bring: a current chain
/// set as one of them is not the user's own work.
fn chain_change(
    current: &[InsertModel],
    (new, source): (&[InsertModel], Source),
    presets: &[Vec<InsertModel>],
) -> ChainChange {
    let own = !current.is_empty() && !presets.iter().any(|chain| same_chain(chain, current));
    match (new.is_empty(), current.is_empty()) {
        (true, true) => ChainChange::Nothing,
        (true, false) if own && source == Source::User => ChainChange::Cleared,
        (true, false) if own => ChainChange::Kept,
        (true, false) => ChainChange::Removed,
        (false, _) if own && !same_chain(current, new) => ChainChange::Replaced,
        (false, _) => ChainChange::Added,
    }
}

/// The status line after loading the preset `name` with `count` effects.
fn chain_message(change: ChainChange, name: &str, count: usize) -> Option<String> {
    let plural = if count == 1 { "" } else { "s" };
    let text = match change {
        ChainChange::Nothing => return None,
        ChainChange::Added => format!("{name}: with {count} effect{plural}"),
        ChainChange::Replaced => format!("{name}: with {count} effect{plural}, yours replaced"),
        ChainChange::Removed => format!("{name}: preset effects removed"),
        ChainChange::Kept => format!("{name}: your effects stay on"),
        ChainChange::Cleared => format!("{name}: saved without effects, yours removed"),
    };
    Some(text)
}

/// The edits that turn the channel chain `current` of `patch` into `new`.
fn chain_edits(patch: PatchId, current: &[InsertModel], new: &[InsertModel]) -> Vec<Edit> {
    if same_chain(current, new) {
        return Vec::new();
    }
    let target = StripId::Channel(patch);
    let remove = (0..current.len())
        .rev()
        .map(|index| Edit::RemoveInsert { target, index });
    let add = new
        .iter()
        .enumerate()
        .map(|(index, insert)| Edit::AddInsert {
            target,
            index,
            insert: insert.clone(),
        });
    remove.chain(add).collect()
}

impl App {
    /// The effects of the channel of `patch`.
    pub(crate) fn channel_chain(&self, patch: PatchId) -> &[InsertModel] {
        self.strip_inserts(StripId::Channel(patch))
    }

    /// Replaces the edited patch with `chosen`, and the channel's effects by
    /// the rule of [`chain_change`]; `presets` are the chains of the presets
    /// on offer. A pad's patch keeps its name, which is the pad's. Level, pan,
    /// mute and sends of the channel stay.
    pub(crate) fn load_preset(
        &mut self,
        (chosen, source): (Preset, Source),
        presets: &[Vec<InsertModel>],
    ) {
        let on_kit = self.edited_kit().is_some();
        let Some(current) = self.edited_patch_spec() else {
            return;
        };
        let (id, pad_name) = (current.id, current.name.clone());
        let preset_name = chosen.patch.name.clone();
        let label = format!("Patch: {preset_name}");
        let name = if on_kit {
            pad_name
        } else {
            preset_name.clone()
        };
        let patch = PatchSpec {
            id,
            name,
            ..chosen.patch
        };
        let chain = self.channel_chain(id);
        let change = chain_change(chain, (&chosen.effects, source), presets);
        let mut edits = vec![Edit::SetPatch { patch }];
        if change != ChainChange::Kept {
            edits.extend(chain_edits(id, chain, &chosen.effects));
        }
        // Said first, so that a failure of the edit is said instead.
        if let Some(message) = chain_message(change, &preset_name, chosen.effects.len()) {
            self.set_status(message);
        }
        self.edit(&label, Edit::Group(edits), None);
    }

    /// Replaces the effects of the edited sound with those of `chain`; the rest
    /// of its channel stays. `presets` are the chains that presets bring.
    pub(crate) fn load_chain(&mut self, chain: &Chain, presets: &[Vec<InsertModel>]) {
        let Some(id) = self.edited_patch_spec().map(|patch| patch.id) else {
            return;
        };
        let Chain { name, effects } = chain;
        let current = self.channel_chain(id);
        let edits = chain_edits(id, current, effects);
        if edits.is_empty() {
            return self.set_status(format!("{name}: these effects are on already"));
        }
        let change = chain_change(current, (effects, Source::User), presets);
        // Said first, so that a failure of the edit is said instead.
        if let Some(message) = chain_message(change, name, effects.len()) {
            self.set_status(message);
        }
        self.edit(&format!("Effects: {name}"), Edit::Group(edits), None);
    }
}

#[cfg(test)]
mod tests {
    use project::model::EffectKind;

    use super::*;

    /// The picker always lists the preset being loaded, so only a direct call
    /// has a chain that is the preset's own and in no list.
    #[test]
    fn a_chain_already_set_as_the_preset_sets_it_is_not_said_to_be_replaced() {
        let chain = [InsertModel {
            kind: EffectKind::Delay,
            ..InsertModel::default()
        }];
        for source in [Source::Factory, Source::User] {
            let change = chain_change(&chain, (&chain, source), &[]);
            assert_eq!(change, ChainChange::Added);
        }
    }
}
