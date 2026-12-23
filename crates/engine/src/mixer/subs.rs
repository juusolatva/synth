//! The channel strips of the instruments (M13b): per track slot one strip for
//! each drum pad and one for the synth. A channel strip takes what its pad or
//! synth played, and is summed into its track's strip. Its sends follow the
//! track (`Strip::follow`). Channels have no meter and take no part in solo.

use dsp::StereoBuf;
use dsp::pan::PanLaw;
use project::ids::{MAX_TRACKS, SYNTH_SUB};
use project::model::MAX_PADS;
use project::routing::STRIP_COUNT;

use super::Mixer;
use super::strip::{Sends, Strip};
use super::taps::Bus;
use crate::effects::ProcessCtx;
use crate::instrument::Instrument;

/// The pads of a kit, then the synth.
const SUBS: usize = SYNTH_SUB as usize + 1;
const _: () = assert!(MAX_PADS == SYNTH_SUB as usize);

/// The channel strips of one track slot, by sub.
type TrackSubs = [Option<Box<Strip>>; SUBS];

/// Preallocated room for every channel strip.
#[derive(Debug)]
pub(super) struct Subs {
    strips: Box<[TrackSubs]>,
    /// Bit `sub` of entry `track`: that strip is there.
    masks: [u32; MAX_TRACKS],
}

impl Subs {
    /// No strips. Allocates.
    pub(super) fn new() -> Self {
        Self {
            strips: (0..MAX_TRACKS)
                .map(|_| std::array::from_fn(|_| None))
                .collect(),
            masks: [0; MAX_TRACKS],
        }
    }

    fn mask(&self, track: usize) -> u32 {
        self.masks.get(track).copied().unwrap_or(0)
    }

    fn slot(&mut self, track: u8, sub: u8) -> Option<&mut Option<Box<Strip>>> {
        self.strips
            .get_mut(usize::from(track))?
            .get_mut(usize::from(sub))
    }

    pub(super) fn get_mut(&mut self, track: u8, sub: u8) -> Option<&mut Strip> {
        self.slot(track, sub)?.as_deref_mut()
    }

    /// Puts `strip` at `(track, sub)`, settled: a channel's pan law is always
    /// `Zero` (the track strip applies the project's) and it is audible unless
    /// muted itself. `Ok` holds the strip it replaced; `Err` gives the strip
    /// back when the address is out of range.
    pub(super) fn install(
        &mut self,
        (track, sub): (u8, u8),
        mut strip: Box<Strip>,
    ) -> Result<Option<Box<Strip>>, Box<Strip>> {
        strip.snap_pan(PanLaw::Zero);
        let audible = !strip.mute;
        strip.snap_mute(audible);
        let Some(slot) = self.slot(track, sub) else {
            return Err(strip);
        };
        let old = slot.replace(strip);
        self.masks[usize::from(track)] |= 1 << sub;
        Ok(old)
    }

    pub(super) fn remove(&mut self, track: u8, sub: u8) -> Option<Box<Strip>> {
        let old = self.slot(track, sub)?.take()?;
        self.masks[usize::from(track)] &= !(1 << sub);
        Some(old)
    }

    /// The strips there are, of every track.
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Strip> {
        self.strips
            .iter_mut()
            .zip(&self.masks)
            .filter(|(_, mask)| **mask != 0)
            .flat_map(|(subs, _)| subs.iter_mut().filter_map(Option::as_deref_mut))
    }

    pub(super) fn begin_block(&mut self) {
        for s in self.all_mut() {
            let audible = !s.mute;
            s.begin_block(PanLaw::Zero, audible);
        }
    }

    pub(super) fn settle(&mut self) {
        for s in self.all_mut() {
            s.snap_pan(PanLaw::Zero);
            let audible = !s.mute;
            s.snap_mute(audible);
        }
    }
}

impl Mixer {
    /// Starts a track's block by clearing what its instrument renders into.
    /// Returns the mask of pads that have a channel strip, or `None` when the
    /// slot has no strip.
    pub(crate) fn begin_track(&mut self, slot: usize) -> Option<u16> {
        self.tracks.get_mut(slot)?.as_deref_mut()?.input.clear();
        let mask = self.subs.mask(slot);
        if mask != 0 {
            for s in self.subs.strips[slot].iter_mut().flatten() {
                s.input.clear();
            }
        }
        // The pads are the low 16 bits.
        Some(mask as u16)
    }

    /// Where the instrument of track `slot` renders (but for the pads with a
    /// channel): the synth's channel if there is one, else the track strip.
    pub(crate) fn instrument_input(&mut self, slot: usize) -> Option<&mut StereoBuf> {
        let synth = usize::from(SYNTH_SUB);
        let strip = if self.subs.mask(slot) >> synth & 1 == 1 {
            self.subs.strips[slot][synth].as_deref_mut()
        } else {
            self.tracks.get_mut(slot)?.as_deref_mut()
        };
        strip.map(|s| &mut s.input)
    }

    /// Takes what each split pad played into its channel strip.
    pub(crate) fn collect_pads(&mut self, slot: usize, instrument: &dyn Instrument) {
        if self.subs.mask(slot) == 0 {
            return;
        }
        for (pad, strip) in (0..SYNTH_SUB).zip(&mut self.subs.strips[slot]) {
            let played = instrument.pad_output(pad);
            if let (Some(strip), Some(played)) = (strip.as_deref_mut(), played) {
                strip.input = *played;
            }
        }
    }

    /// Runs the channel strips of track `slot` and sums them into the track
    /// strip's input. Call before [`process_track`](Self::process_track).
    /// Returns the count of non-finite samples replaced.
    pub(crate) fn process_subs(&mut self, slot: usize, ctx: &ProcessCtx) -> u32 {
        if self.subs.mask(slot) == 0 {
            return 0;
        }
        let Some(track) = self.tracks[slot].as_deref_mut() else {
            return 0;
        };
        let follow = track.follow();
        let mut bad = 0;
        for strip in self.subs.strips[slot].iter_mut().flatten() {
            let mut bus = Bus {
                dry: &mut self.scratch_dry,
                taps: &mut self.taps,
                routing: &self.routing,
                // Outside the routing table: no keys, no taps.
                index: STRIP_COUNT,
            };
            let sends = Sends {
                returns: &mut self.returns,
                follow: Some(&follow),
            };
            bad += strip.process(ctx, &mut bus, Some(sends));
            strip.add_into(&mut track.input);
        }
        bad
    }

    /// Takes one channel strip of track `slot` out, until there is none.
    pub(crate) fn take_sub(&mut self, track: u8) -> Option<Box<Strip>> {
        let mask = self.subs.mask(usize::from(track));
        if mask == 0 {
            return None;
        }
        self.subs.remove(track, mask.trailing_zeros() as u8)
    }

    /// The channel strips, as `(track, sub, strip)`.
    pub(crate) fn sub_strips(&self) -> impl Iterator<Item = (u8, u8, &Strip)> {
        (0u8..).zip(&self.subs.strips).flat_map(|(track, subs)| {
            (0u8..)
                .zip(subs)
                .filter_map(move |(sub, s)| Some((track, sub, s.as_deref()?)))
        })
    }
}
