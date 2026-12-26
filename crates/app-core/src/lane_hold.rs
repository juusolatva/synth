//! Knobs turned under an automation lane (PLAN.md 4.3). The engine holds the
//! lane off from the `SetParam` on; the app says so, and lets the lanes drive
//! again once the knob is let go.

use std::sync::Arc;

use engine::{Command, TransportCmd};
use project::automation::compile_lane;
use project::compile::Score;
use project::dirty::{Dirty, MixerOp};
use project::ids::ParamId;

use crate::app::App;
use crate::auto_names::long_name;
use crate::translate::ops_to_commands;

/// A knob is let go this long after it was last turned.
pub(crate) const LET_GO_MS: u64 = 1000;

/// The knobs that took over from their lanes, as far as the app knows.
#[derive(Debug, Default)]
pub(crate) struct LaneHold {
    /// The score the engine was last sent.
    score: Option<Arc<Score>>,
    /// Empty while no knob is held.
    held: Vec<ParamId>,
    /// When one of them was last turned.
    turned_ms: u64,
    /// The engine may hold a lane that `held` does not name. While its queue
    /// is full, a newer score takes the place of an unsent one, so the engine
    /// can miss the score that ends a hold, or get a value behind the score
    /// that drives it.
    stray: bool,
}

impl LaneHold {
    pub(crate) fn score(&self) -> Option<Arc<Score>> {
        self.score.clone()
    }

    /// The `SetScore` of `score`, kept as the one the engine has. The engine
    /// ends the holds of what it does not drive.
    pub(crate) fn score_command(&mut self, score: Score) -> Command {
        let held = self.held.len();
        self.held.retain(|&id| score.drives(id));
        self.stray |= self.held.len() < held;
        let score = Arc::new(score);
        self.score = Some(Arc::clone(&score));
        Command::SetScore(score)
    }

    /// A transport command to send. All but a pause end the engine's holds.
    pub(crate) fn transport_command(&mut self, cmd: TransportCmd) -> Command {
        if !matches!(cmd, TransportCmd::Pause) {
            self.release();
        }
        Command::Transport(cmd)
    }

    /// Ends the hold: the engine was, or is about to be, told so.
    pub(crate) fn release(&mut self) {
        self.held.clear();
        self.stray = false;
    }

    /// Looks through a batch, after its knobs were noted, for values that the
    /// engine could take for the turn of a knob.
    pub(crate) fn note_strays(&mut self, cmds: &[Command]) {
        let Some(score) = self.score.as_deref() else {
            return;
        };
        if cmds.last() == Some(&Command::FollowLanes) {
            return;
        }
        self.stray |= cmds.iter().any(|cmd| match cmd {
            Command::SetParam { id, .. } => score.drives(*id) && !self.held.contains(id),
            _ => false,
        });
    }

    /// Whether a knob holds `id`.
    #[cfg(test)]
    pub(crate) fn holds(&self, id: ParamId) -> bool {
        self.held.contains(&id)
    }

    /// Whether a lane the engine may hold waits for a held knob to be let go:
    /// `FollowLanes` ends every hold, so it goes out with that knob's release.
    #[cfg(test)]
    pub(crate) fn stray_waits(&self) -> bool {
        self.stray && !self.held.is_empty()
    }

    /// Takes in the knobs turned at `now_ms`. Returns the first that was not
    /// held yet.
    fn turn(&mut self, ids: &[ParamId], now_ms: u64) -> Option<ParamId> {
        let mut first = None;
        for &id in ids {
            self.turned_ms = now_ms;
            if !self.held.contains(&id) {
                self.held.push(id);
                first = first.or(Some(id));
            }
        }
        first
    }

    /// Whether the engine is to be told now. `free`: a held knob may be let
    /// go, which waits for its last turn; a stray hold alone never waits.
    fn is_due(&self, now_ms: u64, free: bool) -> bool {
        if self.held.is_empty() {
            return self.stray;
        }
        free && now_ms.saturating_sub(self.turned_ms) >= LET_GO_MS
    }
}

/// Whether `op` is a knob turned, not something switched or rebuilt.
fn is_knob(op: &MixerOp) -> bool {
    matches!(
        op,
        MixerOp::Param { .. }
            | MixerOp::InsertParam { .. }
            | MixerOp::InsertBypass { .. }
            | MixerOp::PatchParam { .. }
            | MixerOp::SendSet {
                level_only: true,
                ..
            }
    )
}

fn has_lanes(score: &Score) -> bool {
    score.tracks.iter().flatten().any(|t| !t.lanes.is_empty())
}

impl App {
    /// What the batch of an edit ends with for the lanes. An edited lane is
    /// heard, over any knob; else the knobs the edit turned are noted.
    /// `before` is the score the engine had; `renumbered` is that of the
    /// batch's [`Translation`](crate::translate::Translation).
    pub(crate) fn hold_or_follow(
        &mut self,
        before: Option<&Score>,
        dirty: &Dirty,
        renumbered: Option<usize>,
    ) -> Option<Command> {
        if dirty.lanes || renumbered.is_some() {
            self.lane_hold.release();
        }
        if dirty.lanes {
            return Some(Command::FollowLanes);
        }
        if let Some(before) = before {
            self.note_turned_knobs(before, dirty, renumbered.unwrap_or(0));
        }
        None
    }

    /// Notes the knobs of `dirty`, from mixer op `from` on, that a lane drives
    /// both in `before`, the score the engine had, and in the one it gets.
    fn note_turned_knobs(&mut self, before: &Score, dirty: &Dirty, from: usize) {
        let (Some(now), Some(sample_rate)) = (self.lane_hold.score.as_deref(), self.engine_rate())
        else {
            return;
        };
        if !has_lanes(before) || !has_lanes(now) {
            return;
        }
        let knobs = Dirty {
            mixer_ops: dirty.mixer_ops[from..]
                .iter()
                .filter(|op| is_knob(op))
                .cloned()
                .collect(),
            patches: dirty.patches.clone(),
            ..Dirty::default()
        };
        let cmds = ops_to_commands(&self.project, sample_rate, &knobs).cmds;
        let ids: Vec<ParamId> = cmds
            .iter()
            .filter_map(|cmd| match cmd {
                Command::SetParam { id, .. } => Some(*id),
                _ => None,
            })
            .filter(|&id| before.drives(id) && now.drives(id))
            .collect();
        if let Some(id) = self.lane_hold.turn(&ids, self.now_ms) {
            self.say_held(id);
        }
    }

    fn say_held(&mut self, id: ParamId) {
        let Some(name) = self.lane_name(id) else {
            return;
        };
        let when = if self.playing {
            "you let go"
        } else {
            "playback starts"
        };
        self.set_status(format!(
            "{name} is automated: the lane takes over when {when}"
        ));
    }

    /// The name of the parameter whose lane drives `id`.
    fn lane_name(&self, id: ParamId) -> Option<String> {
        let tracks = &self.project.tracks;
        let track = tracks.iter().find(|t| t.slot.0 == id.slot())?;
        let (target, _) = track.lanes().find(|(target, _)| {
            compile_lane(&self.project, track, target).is_some_and(|l| l.id == id)
        })?;
        Some(long_name(&self.project, track, &target))
    }

    /// Sends one transport command, ending the holds it ends.
    pub(crate) fn send_transport(&mut self, cmd: TransportCmd) {
        let cmd = self.lane_hold.transport_command(cmd);
        self.outbox.push(cmd);
    }

    /// Once per frame: while the song plays, a knob turned long enough ago
    /// gives way to its lane again. A drag holds on to it. What the engine may
    /// hold without a knob goes with it, or at once when no knob is held.
    pub(crate) fn let_go_of_knobs(&mut self) {
        let free = self.playing && self.ui.drag.is_none();
        if self.lane_hold.is_due(self.now_ms, free) {
            self.lane_hold.release();
            self.outbox.push(Command::FollowLanes);
        }
    }
}
