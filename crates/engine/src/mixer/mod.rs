//! The mixer (PLAN.md 5.1, 5.2): track strips, return strips, the master
//! strip and the instruments' channel strips, plus solo and mute logic and
//! the routing outputs.
//!
//! Strips are installed and replaced by commands; the audio thread only moves
//! boxes in and out of the slot arrays and hands the old ones back for
//! retirement.

use dsp::StereoBuf;
use dsp::pan::PanLaw as DspPanLaw;
use project::ids::{MAX_INSERTS, MAX_RETURNS, MAX_TRACKS};
use project::model::{Output, PanLaw};
use project::routing::{MASTER_INDEX, RETURN_BASE, RoutingTable, STRIP_COUNT};

use crate::effects::ProcessCtx;
use crate::meter::{MeterBank, MeterSlot};

mod lane_slots;
pub mod level;
mod strip;
mod subs;
mod swap;
mod taps;

pub use strip::{InsertConfig, InsertSlot, Strip, StripInit, StripKind};
pub use swap::{EffectBox, InsertSwap, InstrumentBox, InstrumentSwap, StripRef, StripSwap};

pub(crate) use strip::{ReturnBank, Sends, sanitize};
use subs::Subs;
use taps::{Bus, Taps};

/// Whether a strip passes audio given the solo state (PLAN.md 5.2). Returns
/// and tracks use the same rule; the master is always audible.
#[must_use]
pub fn audible(any_solo: bool, mute: bool, solo: bool, solo_safe: bool) -> bool {
    !mute && (!any_solo || solo || solo_safe)
}

/// The model's pan law as the dsp law.
#[must_use]
pub fn dsp_law(law: PanLaw) -> DspPanLaw {
    match law {
        PanLaw::Zero => DspPanLaw::Zero,
        PanLaw::Minus3dB => DspPanLaw::Minus3dB,
        PanLaw::Minus4_5dB => DspPanLaw::Minus4_5dB,
        PanLaw::Minus6dB => DspPanLaw::Minus6dB,
    }
}

/// The strip at routing index `index` (tracks, returns, master).
fn strip_at<'a>(
    tracks: &'a mut [Option<Box<Strip>>; MAX_TRACKS],
    returns: &'a mut ReturnBank,
    master: &'a mut Strip,
    index: usize,
) -> Option<&'a mut Strip> {
    match index {
        0..MAX_TRACKS => tracks[index].as_deref_mut(),
        RETURN_BASE..MASTER_INDEX => returns[index - RETURN_BASE].as_deref_mut(),
        MASTER_INDEX => Some(master),
        _ => None,
    }
}

/// The routing-table index of a strip; channel strips are not in the table.
fn routing_index(target: StripRef) -> Option<usize> {
    match target {
        StripRef::Track(s) => Some(usize::from(s)),
        StripRef::Return(s) => Some(RETURN_BASE + usize::from(s)),
        StripRef::Master => Some(MASTER_INDEX),
        StripRef::Sub { .. } => None,
    }
}

#[derive(Debug)]
pub struct Mixer {
    tracks: [Option<Box<Strip>>; MAX_TRACKS],
    returns: ReturnBank,
    /// Holds inserts only; its fader and limiter are the master chain.
    master: Box<Strip>,
    /// The channel strips, summed into their tracks.
    subs: Subs,
    routing: Box<RoutingTable>,
    pan_law: PanLaw,
    any_solo: bool,
    solo_dirty: bool,
    /// Bit s: the meter of track slot s needs one `publish_silent`.
    silent_tracks: u64,
    silent_returns: u8,
    scratch_dry: StereoBuf,
    taps: Taps,
    /// A new table arrived since the last block (debug check).
    routing_changed: bool,
}

impl Mixer {
    /// No strips, law `Zero`, the default routing table. Allocates.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            tracks: std::array::from_fn(|_| None),
            returns: std::array::from_fn(|_| None),
            master: Strip::new(StripKind::Master, sample_rate),
            subs: Subs::new(),
            routing: Box::default(),
            pan_law: PanLaw::Zero,
            any_solo: false,
            solo_dirty: false,
            silent_tracks: 0,
            silent_returns: 0,
            scratch_dry: StereoBuf::SILENT,
            taps: Taps::new(),
            routing_changed: false,
        }
    }

    pub(crate) fn pan_law(&self) -> PanLaw {
        self.pan_law
    }

    pub(crate) fn set_pan_law(&mut self, law: PanLaw) {
        self.pan_law = law;
    }

    pub(crate) fn routing(&self) -> &RoutingTable {
        &self.routing
    }

    /// Installs a routing table and returns the old one for retirement. A
    /// key-taking insert whose own applied key differs from the new table's
    /// entry at its position is reset, so a detector never carries state from
    /// the old source. The key travels with the insert, so moving one past
    /// another keeps its state.
    pub(crate) fn replace_routing(&mut self, table: Box<RoutingTable>) -> Box<RoutingTable> {
        self.solo_dirty = true;
        self.routing_changed = true;
        let old = std::mem::replace(&mut self.routing, table);
        self.apply_keys(false);
        old
    }

    /// Stores the table's key into every insert (`quiet`) or applies it,
    /// resetting key-taking inserts whose key changed. Float stores only (the
    /// Delay reset is O(1)); nothing allocates.
    fn apply_keys(&mut self, quiet: bool) {
        for index in 0..STRIP_COUNT {
            self.apply_strip_keys(index, quiet);
        }
    }

    fn apply_strip_keys(&mut self, index: usize, quiet: bool) {
        let Self {
            tracks,
            returns,
            master,
            routing,
            ..
        } = self;
        let Some(strip) = strip_at(tracks, returns, master, index) else {
            return;
        };
        for pos in 0..MAX_INSERTS {
            if let Some(slot) = strip.insert_mut(pos) {
                slot.apply_key(routing.keys[index * MAX_INSERTS + pos], quiet);
            }
        }
    }

    /// Gives a freshly installed strip the table's keys without a reset (a
    /// new effect has nothing to clear).
    pub(crate) fn adopt_keys(&mut self, target: StripRef) {
        if let Some(index) = routing_index(target) {
            self.apply_strip_keys(index, true);
        }
    }

    /// The same for one new insert; the strip's other inserts keep the keys
    /// they carry, so a table that follows still resets what really changed.
    pub(crate) fn adopt_insert_key(&mut self, target: StripRef, pos: usize) {
        let Some(index) = routing_index(target) else {
            return;
        };
        let key = self.routing.key(index, pos);
        if let Some(slot) = self.strip_mut(target).and_then(|s| s.insert_mut(pos)) {
            slot.apply_key(key, true);
        }
    }

    /// The largest master-insert gain reduction since the last call (dB).
    pub(crate) fn take_master_insert_gr_db(&mut self) -> f32 {
        self.master.take_insert_gr_db()
    }

    pub(crate) fn mark_solo_dirty(&mut self) {
        self.solo_dirty = true;
    }

    pub(crate) fn track(&self, slot: usize) -> Option<&Strip> {
        self.tracks.get(slot).and_then(Option::as_deref)
    }

    pub(crate) fn return_strip(&self, slot: usize) -> Option<&Strip> {
        self.returns.get(slot).and_then(Option::as_deref)
    }

    pub(crate) fn master(&self) -> &Strip {
        &self.master
    }

    pub(crate) fn strip_mut(&mut self, target: StripRef) -> Option<&mut Strip> {
        match target {
            StripRef::Track(s) => self.tracks.get_mut(usize::from(s)),
            StripRef::Return(s) => self.returns.get_mut(usize::from(s)),
            StripRef::Master => return Some(&mut self.master),
            StripRef::Sub { track, sub } => return self.subs.get_mut(track, sub),
        }
        .and_then(Option::as_deref_mut)
    }

    /// Fades in a channel strip that was installed where there was none.
    pub(crate) fn fade_in_channel(&mut self, target: StripRef) {
        if let StripRef::Sub { track, sub } = target
            && let Some(Some(above)) = self.tracks.get(usize::from(track))
            && let Some(new) = self.subs.get_mut(track, sub)
        {
            new.fade_in_beside(above);
        }
    }

    /// Installs `strip` at `target`. `Ok` holds the strip it replaced; `Err`
    /// gives the strip back when the slot is out of range.
    pub(crate) fn install(
        &mut self,
        target: StripRef,
        mut strip: Box<Strip>,
    ) -> Result<Option<Box<Strip>>, Box<Strip>> {
        if let StripRef::Sub { track, sub } = target {
            return self.subs.install((track, sub), strip);
        }
        strip.snap_pan(self::dsp_law(self.pan_law));
        let replaced = match target {
            StripRef::Track(s) => match self.tracks.get_mut(usize::from(s)) {
                Some(slot) => slot.replace(strip),
                None => return Err(strip),
            },
            StripRef::Return(s) => match self.returns.get_mut(usize::from(s)) {
                Some(slot) => slot.replace(strip),
                None => return Err(strip),
            },
            StripRef::Master => Some(std::mem::replace(&mut self.master, strip)),
            StripRef::Sub { .. } => unreachable!("installed above"),
        };
        self.adopt_keys(target);
        // The new strip's own solo flag counts, so refresh after placing it,
        // then start its mute ramp settled on what the solo state implies.
        self.refresh_any_solo();
        let any_solo = self.any_solo;
        if let Some(s) = self
            .strip_mut(target)
            .filter(|_| target != StripRef::Master)
        {
            let on = audible(any_solo, s.mute, s.solo, s.solo_safe);
            s.snap_mute(on);
        }
        Ok(replaced)
    }

    /// Removes a track, return or channel strip (the master cannot be
    /// removed) and marks a track's or return's meter for one silent publish.
    pub(crate) fn remove(&mut self, target: StripRef) -> Option<Box<Strip>> {
        if let StripRef::Sub { track, sub } = target {
            return self.subs.remove(track, sub);
        }
        self.solo_dirty = true;
        match target {
            StripRef::Track(s) if usize::from(s) < MAX_TRACKS => {
                self.silent_tracks |= 1 << s;
                self.tracks[usize::from(s)].take()
            }
            StripRef::Return(s) if usize::from(s) < MAX_RETURNS => {
                self.silent_returns |= 1 << s;
                self.returns[usize::from(s)].take()
            }
            _ => None,
        }
    }

    /// Puts every strip's mute and pan ramps straight onto the end state of
    /// the solo, mute, routing and pan law now in place. A freshly built
    /// mixer ends its setup batch with this, so strips installed before the
    /// last solo or routing command do not fade in or out audibly. Live
    /// solo and mute changes never call it and still ramp.
    pub(crate) fn settle(&mut self) {
        self.refresh_any_solo();
        let law = self::dsp_law(self.pan_law);
        let any_solo = self.any_solo;
        for s in self.tracks.iter_mut().chain(&mut self.returns).flatten() {
            s.snap_pan(law);
            s.snap_mute(audible(any_solo, s.mute, s.solo, s.solo_safe));
        }
        self.subs.settle();
    }

    /// Ends a block of automation: every track strip and insert lets go of
    /// what no lane drove since the last call. `settle` also puts the ramps of
    /// the driven ones straight onto their lane values.
    pub(crate) fn sweep_lanes(&mut self, settle: bool) {
        let law = self::dsp_law(self.pan_law);
        for s in self.tracks.iter_mut().flatten() {
            s.sweep_lanes();
            if settle {
                s.settle_lanes(law);
            }
        }
    }

    /// Publishes the meter totals a strip collected since the last callback
    /// before it is retired (lock-free `fetch_max`), so a replaced or removed
    /// strip does not swallow a peak. The master has no strip meter slot.
    pub(crate) fn publish_retired(target: StripRef, strip: &mut Strip, bank: &MeterBank) {
        match target {
            StripRef::Track(s) => bank.track(usize::from(s)).publish(&mut strip.meter),
            StripRef::Return(s) => bank.return_(usize::from(s)).publish(&mut strip.meter),
            StripRef::Master | StripRef::Sub { .. } => {}
        }
    }

    /// A strip was installed into a previously empty slot: zeroes the slot's
    /// levels, so the totals of an earlier strip (published before it was
    /// removed, and never taken since because nobody polls an empty slot) do
    /// not show on the new one.
    pub(crate) fn clear_slot_levels(target: StripRef, bank: &MeterBank) {
        match target {
            StripRef::Track(s) => bank.track(usize::from(s)).clear_levels(),
            StripRef::Return(s) => bank.return_(usize::from(s)).clear_levels(),
            StripRef::Master | StripRef::Sub { .. } => {}
        }
    }

    /// Whether some audible track soloes (key-only tracks never count).
    fn refresh_any_solo(&mut self) {
        let outputs = &self.routing.outputs;
        self.any_solo = self
            .tracks
            .iter()
            .zip(outputs)
            .any(|(s, &out)| out != Output::None && s.as_ref().is_some_and(|s| s.solo));
        self.solo_dirty = false;
    }

    /// Starts a block: every live strip gets its mute target, pan targets and
    /// ramp spans; the buses are cleared.
    pub(crate) fn begin_block(&mut self) {
        if std::mem::take(&mut self.routing_changed) {
            debug_assert!(self.routing.order_is_valid(), "invalid processing order");
        }
        self.taps.begin_block();
        self.silence_missing_sources();
        if self.solo_dirty {
            self.refresh_any_solo();
        }
        let law = self::dsp_law(self.pan_law);
        let any_solo = self.any_solo;
        for s in self.tracks.iter_mut().chain(&mut self.returns).flatten() {
            let on = audible(any_solo, s.mute, s.solo, s.solo_safe);
            s.begin_block(law, on);
        }
        self.subs.begin_block();
        for s in self.returns.iter_mut().flatten() {
            s.input.clear();
        }
        self.master.input.clear();
    }

    /// A tapped track without a strip gives a silent key.
    fn silence_missing_sources(&mut self) {
        let tapped = self.routing.tapped_pre | self.routing.tapped_post;
        for slot in (0..MAX_TRACKS).filter(|&s| tapped >> s & 1 == 1) {
            if self.tracks[slot].is_none() {
                self.taps.silence(slot);
            }
        }
    }

    /// Runs track `slot` (its `input` already holds the instrument output)
    /// and adds it to the sends and the master bus. Returns the count of
    /// non-finite samples replaced.
    pub(crate) fn process_track(&mut self, slot: usize, ctx: &ProcessCtx) -> u32 {
        let Some(mut strip) = self.tracks[slot].take() else {
            return 0;
        };
        let mut bus = Bus {
            dry: &mut self.scratch_dry,
            taps: &mut self.taps,
            routing: &self.routing,
            index: slot,
        };
        let sends = Sends {
            returns: &mut self.returns,
            follow: None,
        };
        let bad = strip.process(ctx, &mut bus, Some(sends));
        if self.routing.outputs[slot] == Output::Master {
            strip.add_into(&mut self.master.input);
        }
        self.tracks[slot] = Some(strip);
        bad
    }

    /// Runs the returns and the master inserts; the master bus ends up in
    /// `out`. Returns the count of non-finite samples replaced.
    pub(crate) fn finish_block(&mut self, ctx: &ProcessCtx, out: &mut StereoBuf) -> u32 {
        let mut bad = 0;
        for slot in 0..MAX_RETURNS {
            let Some(mut strip) = self.returns[slot].take() else {
                continue;
            };
            let mut bus = Bus {
                dry: &mut self.scratch_dry,
                taps: &mut self.taps,
                routing: &self.routing,
                index: RETURN_BASE + slot,
            };
            bad += strip.process(ctx, &mut bus, None);
            strip.add_into(&mut self.master.input);
            self.returns[slot] = Some(strip);
        }
        bad += sanitize(&mut self.master.input);
        let mut bus = Bus {
            dry: &mut self.scratch_dry,
            taps: &mut self.taps,
            routing: &self.routing,
            index: MASTER_INDEX,
        };
        bad += self.master.run_inserts(ctx, &mut bus);
        *out = self.master.input;
        bad
    }

    /// The next live track slot in processing order after `done` (a mask of
    /// processed slots): the table's order first, then ascending slots.
    pub(crate) fn next_track(&self, done: u64) -> Option<usize> {
        let ordered = self
            .routing
            .order()
            .iter()
            .map(|&s| usize::from(s))
            .find(|&s| s < MAX_TRACKS && done >> s & 1 == 0 && self.tracks[s].is_some());
        ordered
            .or_else(|| (0..MAX_TRACKS).find(|&s| done >> s & 1 == 0 && self.tracks[s].is_some()))
    }

    /// Publishes every strip's meter (once per callback).
    pub(crate) fn publish_meters(&mut self, bank: &MeterBank) {
        for (i, s) in self.tracks.iter_mut().enumerate() {
            publish_strip(s, self.silent_tracks, i, bank.track(i));
        }
        for (i, s) in self.returns.iter_mut().enumerate() {
            publish_strip(s, u64::from(self.silent_returns), i, bank.return_(i));
        }
        self.silent_tracks = 0;
        self.silent_returns = 0;
    }
}

/// Publishes one strip's meter, or a single silent reading when the strip was
/// removed since the last callback (bit `i` of `silent`).
fn publish_strip(strip: &mut Option<Box<Strip>>, silent: u64, i: usize, slot: &MeterSlot) {
    match strip {
        Some(s) => slot.publish(&mut s.meter),
        None if silent >> i & 1 == 1 => slot.publish_silent(),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(any_solo, mute, solo, solo_safe) -> audible`, written out by hand.
    const TABLE: [(bool, bool, bool, bool, bool); 16] = [
        (false, false, false, false, true),
        (false, false, false, true, true),
        (false, false, true, false, true),
        (false, false, true, true, true),
        (false, true, false, false, false),
        (false, true, false, true, false),
        (false, true, true, false, false),
        (false, true, true, true, false),
        (true, false, false, false, false),
        (true, false, false, true, true),
        (true, false, true, false, true),
        (true, false, true, true, true),
        (true, true, false, false, false),
        (true, true, false, true, false),
        (true, true, true, false, false),
        (true, true, true, true, false),
    ];

    #[test]
    fn audible_truth_table() {
        for (any, mute, solo, safe, expected) in TABLE {
            assert_eq!(
                audible(any, mute, solo, safe),
                expected,
                "any_solo={any} mute={mute} solo={solo} solo_safe={safe}"
            );
        }
    }

    #[test]
    fn law_mapping_keeps_the_names() {
        assert_eq!(dsp_law(PanLaw::Zero), DspPanLaw::Zero);
        assert_eq!(dsp_law(PanLaw::Minus3dB), DspPanLaw::Minus3dB);
        assert_eq!(dsp_law(PanLaw::Minus4_5dB), DspPanLaw::Minus4_5dB);
        assert_eq!(dsp_law(PanLaw::Minus6dB), DspPanLaw::Minus6dB);
    }

    #[test]
    fn install_replaces_and_rejects_out_of_range() {
        let mut m = Mixer::new(48_000.0);
        let first = Strip::new(StripKind::Track, 48_000.0);
        assert!(matches!(m.install(StripRef::Track(3), first), Ok(None)));
        let second = Strip::new(StripKind::Track, 48_000.0);
        assert!(matches!(m.install(StripRef::Track(3), second), Ok(Some(_))));
        let third = Strip::new(StripKind::Return, 48_000.0);
        assert!(m.install(StripRef::Return(8), third).is_err());
        assert!(m.remove(StripRef::Master).is_none());
    }

    #[test]
    fn insert_order_operations_keep_positions() {
        let mut s = Strip::new(StripKind::Track, 48_000.0);
        let kinds = [
            project::model::EffectKind::Eq,
            project::model::EffectKind::Filter,
            project::model::EffectKind::Drive,
        ];
        for k in kinds {
            let fx = EffectBox(crate::effects::create(k, 48_000.0));
            assert!(s.push_insert(InsertSlot::new(
                fx,
                InsertConfig {
                    kind: k,
                    bypass: false,
                    params: [0.0; 16],
                },
                48_000.0,
            )));
        }
        let order = |s: &Strip| s.inserts().map(|i| i.kind).collect::<Vec<_>>();
        assert!(s.move_insert(0, 2));
        assert_eq!(order(&s), [kinds[1], kinds[2], kinds[0]]);
        assert!(s.move_insert(2, 0));
        assert_eq!(order(&s), kinds);
        assert!(!s.move_insert(0, 3));
        assert!(s.remove_insert(1).is_some());
        assert_eq!(order(&s), [kinds[0], kinds[2]]);
        assert!(s.remove_insert(2).is_none());
    }
}
