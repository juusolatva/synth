//! Handlers of the strip, insert and instrument commands (PLAN.md 2.5). Every
//! box that arrives or is replaced leaves through the garbage queue; a command
//! naming something that does not exist is ignored.

use project::ids::{MAX_INSERTS, MAX_TRACKS, NO_INSERT, ParamId};

use super::events::take_track_events;
use super::{Engine, InstrumentSlot};
use crate::garbage::{Garbage, Retire};
use crate::instrument::NoteEvent;
use crate::mixer::{
    InsertConfig, InsertSlot, InsertSwap, InstrumentSwap, Mixer, Strip, StripRef, StripSwap,
};
use crate::{PadPatchSwap, PatchSwap};

impl Engine {
    /// The instrument of `track`, after handing it the track's pending events,
    /// so "note-on, patch, note-on" keeps its order across a patch swap.
    fn flushed_instrument(&mut self, track: u8) -> Option<&mut InstrumentSlot> {
        let slot = self.instruments.get_mut(usize::from(track))?.as_mut()?;
        let inst = &mut slot.instrument.0;
        take_track_events(&mut self.live, &mut self.live_count, track, |e| {
            inst.handle(e);
        });
        Some(slot)
    }

    /// Runs `change` on the instrument of `track`. A synth releases all its
    /// voices when their number changes, so the song's notes no longer sound
    /// there and are forgotten: a key pressed later releases itself.
    fn change_patch(&mut self, track: u8, change: impl FnOnce(&mut InstrumentSlot)) {
        let voices = |slot: &InstrumentSlot| slot.instrument.0.live_patch().map(|p| p.voices);
        let Some(slot) = self.flushed_instrument(track) else {
            return;
        };
        let before = voices(slot);
        change(slot);
        if voices(slot) != before {
            self.sequencer.release_slot(usize::from(track));
        }
    }

    /// The number of voices, at once instead of with the block's events.
    pub(super) fn set_voices(&mut self, id: ParamId, value: f32) {
        self.change_patch(id.slot(), |slot| {
            slot.instrument.0.handle(NoteEvent::Param { id, value });
        });
    }

    pub(super) fn set_patch(&mut self, swap: Box<PatchSwap>) {
        self.change_patch(swap.track, |slot| {
            slot.instrument.0.set_patch(&swap.patch);
            // A drum kit has no patch of its own to record.
            if let Some(patch) = &mut slot.patch {
                *patch = swap.patch;
            }
        });
        self.garbage
            .retire(Garbage::Patch(Retire::new(swap)), &self.shared);
    }

    pub(super) fn set_pad_patch(&mut self, swap: Box<PadPatchSwap>) {
        if let Some(slot) = self.flushed_instrument(swap.track) {
            slot.instrument.0.set_pad_patch(swap.pad, &swap.patch);
        }
        self.garbage
            .retire(Garbage::PadPatch(Retire::new(swap)), &self.shared);
    }

    /// Pending hits of the track keep the group they were sent under.
    pub(super) fn set_pad_choke(&mut self, track: u8, pad: u8, group: u8) {
        if let Some(slot) = self.flushed_instrument(track) {
            slot.instrument.0.set_pad_choke(pad, group);
        }
    }

    /// Installs the instrument; the new one starts clean, so pending events
    /// of the track are dropped (and `ALL` events marked as seen by it). The
    /// track's channel strips belonged to the old one and are retired.
    pub(super) fn set_instrument(&mut self, mut swap: Box<InstrumentSwap>) {
        let track = usize::from(swap.track);
        if track < MAX_TRACKS
            && let Some(instrument) = swap.instrument.take()
        {
            take_track_events(&mut self.live, &mut self.live_count, swap.track, |_| {});
            self.forget_notes(swap.track);
            self.retire_subs(swap.track);
            let new = InstrumentSlot {
                instrument,
                patch: swap.patch,
            };
            if let Some(old) = self.instruments[track].replace(new) {
                self.garbage.retire(
                    Garbage::Instrument(Retire::new(old.instrument)),
                    &self.shared,
                );
            }
        }
        self.garbage
            .retire(Garbage::InstrumentSwap(Retire::new(swap)), &self.shared);
    }

    pub(super) fn add_strip(&mut self, mut swap: Box<StripSwap>) {
        if let Some(strip) = swap.strip.take() {
            match self.mixer.install(swap.target, strip) {
                Ok(Some(mut old)) => {
                    self.take_over_channel(swap.target, &old);
                    Mixer::publish_retired(swap.target, &mut old, &self.shared.meters);
                    self.garbage
                        .retire(Garbage::Strip(Retire::new(old)), &self.shared);
                }
                Ok(None) => {
                    self.mixer.fade_in_channel(swap.target);
                    Mixer::clear_slot_levels(swap.target, &self.shared.meters);
                }
                Err(rejected) => swap.strip = Some(rejected),
            }
        }
        self.garbage
            .retire(Garbage::StripSwap(Retire::new(swap)), &self.shared);
    }

    /// A channel without settings is dropped from the project, but its strip
    /// plays on until a new one replaces it: that one carries on its signal.
    fn take_over_channel(&mut self, target: StripRef, old: &crate::mixer::Strip) {
        if matches!(target, StripRef::Sub { .. })
            && let Some(new) = self.mixer.strip_mut(target)
        {
            new.take_over(old);
        }
    }

    /// Removes a track, return or channel strip; a track's instrument and
    /// channel strips go with it.
    pub(super) fn remove_strip(&mut self, target: StripRef) {
        if let Some(mut old) = self.mixer.remove(target) {
            Mixer::publish_retired(target, &mut old, &self.shared.meters);
            self.garbage
                .retire(Garbage::Strip(Retire::new(old)), &self.shared);
        }
        if let StripRef::Track(t) = target {
            self.retire_subs(t);
            self.retire_instrument(t);
            self.forget_notes(t);
        }
    }

    fn retire_subs(&mut self, track: u8) {
        while let Some(old) = self.mixer.take_sub(track) {
            self.garbage
                .retire(Garbage::Strip(Retire::new(old)), &self.shared);
        }
    }

    fn retire_instrument(&mut self, track: u8) {
        let old = self
            .instruments
            .get_mut(usize::from(track))
            .and_then(Option::take);
        if let Some(old) = old {
            self.garbage.retire(
                Garbage::Instrument(Retire::new(old.instrument)),
                &self.shared,
            );
        }
    }

    /// Rejected whole (effect retired inside the shell) when the strip is
    /// missing or full.
    pub(super) fn insert_effect(&mut self, mut swap: Box<InsertSwap>) {
        let sr = self.sample_rate as f32;
        let placed = self
            .mixer
            .strip_mut(swap.strip)
            .and_then(|strip| place_insert(strip, &mut swap, sr));
        if let Some(pos) = placed {
            self.mixer.adopt_insert_key(swap.strip, pos);
        }
        self.garbage
            .retire(Garbage::InsertSwap(Retire::new(swap)), &self.shared);
    }

    pub(super) fn remove_insert(&mut self, target: StripRef, slot: u8) {
        let removed = self
            .mixer
            .strip_mut(target)
            .and_then(|s| s.remove_insert(usize::from(slot)));
        if let Some(old) = removed {
            self.garbage.retire(
                Garbage::Effect(Retire::new(old.into_effect())),
                &self.shared,
            );
        }
    }

    pub(super) fn move_insert(&mut self, target: StripRef, from: u8, to: u8) {
        if let Some(strip) = self.mixer.strip_mut(target) {
            strip.move_insert(usize::from(from), usize::from(to));
        }
    }

    /// A strip knob (`insert == NO_INSERT`) or a parameter of one insert.
    /// `value` is not NaN. True if the knob's value changed.
    pub(super) fn set_strip_param(&mut self, target: StripRef, id: ParamId, value: f32) -> bool {
        let Some(strip) = self.mixer.strip_mut(target) else {
            return false;
        };
        if id.insert() == NO_INSERT {
            return strip.set_param(id.param(), value);
        }
        let Some(slot) = strip.insert_mut(usize::from(id.insert())) else {
            return false;
        };
        if id.param() == project::ids::insert::BYPASS {
            slot.set_bypass(value != 0.0)
        } else {
            slot.set_param(id.param(), value)
        }
    }

    pub(super) fn set_solo(&mut self, target: StripRef, on: bool) {
        self.set_flag(target, |s| s.set_solo(on));
        self.mixer.mark_solo_dirty();
    }

    pub(super) fn set_mute(&mut self, target: StripRef, on: bool) {
        self.set_flag(target, |s| s.set_mute(on));
    }

    pub(super) fn set_solo_safe(&mut self, target: StripRef, on: bool) {
        self.set_flag(target, |s| s.set_solo_safe(on));
    }

    /// Flags live on tracks and returns; the master ignores them.
    fn set_flag(&mut self, target: StripRef, f: impl FnOnce(&mut crate::mixer::Strip)) {
        if target == StripRef::Master {
            return;
        }
        if let Some(strip) = self.mixer.strip_mut(target) {
            f(strip);
        }
    }
}

/// Moves the effect of `swap` into the strip, unless the strip is full or the
/// effect is already gone (then `swap` stays whole for retirement).
/// Returns the position it took.
fn place_insert(strip: &mut Strip, swap: &mut InsertSwap, sample_rate: f32) -> Option<usize> {
    if strip.insert_count() >= MAX_INSERTS {
        return None;
    }
    let effect = swap.effect.take()?;
    debug_assert_eq!(
        effect.0.latency(),
        0,
        "effects with latency need delay compensation"
    );
    let config = InsertConfig {
        kind: swap.kind,
        bypass: swap.bypass,
        params: swap.params,
    };
    let slot = InsertSlot::new(effect, config, sample_rate);
    let at = usize::from(swap.slot).min(strip.insert_count());
    let placed = strip.add_insert(at, slot);
    debug_assert!(placed.is_ok());
    placed.ok().map(|()| at)
}
