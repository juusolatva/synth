//! Translation of instrument channels (M13b, PLAN.md 4.4). The project keeps
//! one channel per patch; the engine has a strip per (track, sub) that plays
//! it, so an edit of one channel becomes commands for each of them.

use engine::Command;
use engine::build;
use engine::mixer::StripRef;
use project::ids::{PatchId, ReturnId, SYNTH_SUB, Slot};
use project::model::{Project, StripModel};

/// The strips of the channel of `patch`: one for every synth track and drum
/// pad that plays it.
pub(crate) fn channel_targets(project: &Project, patch: PatchId) -> Vec<StripRef> {
    let mut targets = Vec::new();
    for track in &project.tracks {
        for (pad, used) in project.played_patches(track.instrument) {
            if used == patch {
                targets.push(StripRef::Sub {
                    track: track.slot.0,
                    sub: pad.unwrap_or(SYNTH_SUB),
                });
            }
        }
    }
    targets
}

/// A neutral strip for every target of a channel that was just created, so
/// that the edit which created it ramps from there.
pub(crate) fn neutral_strips(project: &Project, sample_rate: u32, patch: PatchId) -> Vec<Command> {
    channel_targets(project, patch)
        .into_iter()
        .filter_map(|target| match target {
            StripRef::Sub { track, sub } => Some((Slot(track), sub)),
            StripRef::Track(_) | StripRef::Return(_) | StripRef::Master => None,
        })
        .flat_map(|(slot, sub)| {
            let neutral = [(sub, StripModel::default())];
            build::channel_commands(slot, &neutral, &[], sample_rate)
        })
        .collect()
}

/// The channel strips of the track in `slot` after it got another instrument:
/// `channels` in full. A synth that stays one (`rebuild` false) keeps its
/// instrument object, so the engine still has the old sound's strip, which is
/// removed; a new object drops them all by itself.
pub(crate) fn instrument_channels(
    (slot, rebuild): (Slot, bool),
    channels: &[(u8, StripModel)],
    return_slots: &[(ReturnId, Slot)],
    sample_rate: u32,
) -> Vec<Command> {
    let drop_old = (!rebuild).then_some(Command::RemoveStrip(StripRef::Sub {
        track: slot.0,
        sub: SYNTH_SUB,
    }));
    let add = build::channel_commands(slot, channels, return_slots, sample_rate);
    drop_old.into_iter().chain(add).collect()
}
