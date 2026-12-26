//! One channel strip: input buffer, trim, inserts, fader, mute and pan, sends
//! (PLAN.md 5.1, 5.2). Strips are built on the UI thread; the audio thread only
//! moves, steps and retires them.

use dsp::pan::{PanLaw, pan_gains};
use dsp::ramp::{BlockRamp, BlockSpan, LinearRamp};
use dsp::{BLOCK, StereoBuf};
use project::ids::{MAX_INSERTS, MAX_RETURNS, strip};
use project::model::{EffectKind, Tap};
use project::routing::KeyRoute;

use super::lane_slots::LaneSlots;
use super::level::{clamp_level_db, clamp_pan, clamp_trim_db, fader_gain, send_gain, trim_gain};
use super::swap::EffectBox;
use super::taps::{Bus, key_for};
use crate::effects::{MAX_EFFECT_PARAMS, ProcessCtx, param_descs};
use crate::meter::MeterAcc;

/// Smoothing time of trim, fader, pan and send levels.
const GAIN_SMOOTH_S: f32 = 0.010;
/// Length of the mute fade.
const MUTE_RAMP_S: f32 = 0.005;
/// Length of the bypass crossfade.
const BYPASS_RAMP_S: f32 = 0.005;

/// The send `param` addresses in the group starting at `base`.
fn send_index(param: u16, base: u16) -> Option<usize> {
    let r = usize::from(param.checked_sub(base)?);
    (r < MAX_RETURNS).then_some(r)
}

/// Stores `new` in `old` and tells whether that changed it.
fn update<T: PartialEq>(old: &mut T, new: T) -> bool {
    let changed = *old != new;
    *old = new;
    changed
}

mod automation;
mod declick;

use automation::{PAN_SLOT, SEND_SLOT, STRIP_SLOTS, lane_slot};
use declick::Declick;

/// The send buses a track strip adds into.
pub(crate) type ReturnBank = [Option<Box<Strip>>; MAX_RETURNS];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripKind {
    Track,
    Return,
    Master,
    /// A drum pad's or synth's own strip, summed into its track's strip. It
    /// has no meter and never takes part in solo.
    Channel,
}

/// The initial state of a strip built on the UI thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripInit {
    pub trim_db: f32,
    pub fader_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub solo_safe: bool,
    /// `(return slot, level_db, pre_fader)`.
    pub sends: Vec<(u8, f32, bool)>,
}

#[derive(Debug)]
pub(crate) struct SendState {
    pub(crate) level_db: f32,
    level: BlockRamp,
    /// Where the send taps the strip; read through [`Self::pre_fader`].
    pre_fader: bool,
    /// Weight of the pre-fader tap: 1 for a pre-fader send, 0 for a post-fader
    /// one. A flip crossfades the two taps over the gain ramp time, so it
    /// does not step the send by the fader, pan and mute difference.
    pre_mix: BlockRamp,
    span: BlockSpan,
    pre_span: BlockSpan,
}

impl SendState {
    fn new(sample_rate: f32) -> Self {
        Self {
            level_db: dsp::db::SILENCE_DB,
            level: BlockRamp::new(0.0, GAIN_SMOOTH_S, block_rate(sample_rate)),
            pre_fader: false,
            pre_mix: BlockRamp::new(0.0, GAIN_SMOOTH_S, block_rate(sample_rate)),
            span: BlockSpan::default(),
            pre_span: BlockSpan::default(),
        }
    }

    pub(crate) fn pre_fader(&self) -> bool {
        self.pre_fader
    }

    /// Moves the tap, crossfading when the send is live.
    fn set_pre_fader(&mut self, pre: bool) {
        self.pre_fader = pre;
        self.pre_mix.set_target(if pre { 1.0 } else { 0.0 });
    }

    /// Sets the tap with no crossfade (a strip that is built settled).
    fn snap_pre_fader(&mut self, pre: bool) {
        self.pre_fader = pre;
        self.pre_mix.snap(if pre { 1.0 } else { 0.0 });
    }

    /// The gain of the tap at `pre` (true: pre-fader) over this block, or
    /// `None` when the send is silent there. Exactly the level span while the
    /// send sits at that tap.
    fn tap_gain(&self, pre: bool) -> Option<[f32; BLOCK]> {
        let w = if pre {
            self.pre_span
        } else {
            BlockSpan {
                start: 1.0 - self.pre_span.start,
                end: 1.0 - self.pre_span.end,
            }
        };
        if self.is_silent() || w == BlockSpan::default() {
            return None;
        }
        let level = self.span.values();
        if w == (BlockSpan {
            start: 1.0,
            end: 1.0,
        }) {
            return Some(level);
        }
        let w = w.values();
        Some(std::array::from_fn(|i| level[i] * w[i]))
    }

    fn snap_level_db(&mut self, db: f32) {
        self.level_db = clamp_level_db(db);
        self.level.snap(send_gain(self.level_db));
    }

    fn is_silent(&self) -> bool {
        self.span.start == 0.0 && self.span.end == 0.0
    }
}

/// Factors on a strip's send levels, per channel (left, right).
type Sides = [[f32; BLOCK]; 2];

/// What a channel's sends take over from its track's strip over one block, so
/// that a muted or faded track is not heard through the returns.
#[derive(Debug)]
pub(crate) struct Follow {
    /// Pre-fader sends: the track's trim and mute (solo included).
    pre: [f32; BLOCK],
    /// Post-fader sends: also the track's fader and pan.
    post: Sides,
}

/// Where a strip's sends go.
pub(crate) struct Sends<'a> {
    pub(crate) returns: &'a mut ReturnBank,
    /// What a channel's sends take over from its track; `None` for a track.
    pub(crate) follow: Option<&'a Follow>,
}

/// An insert effect in a strip, with its bypass crossfade.
#[derive(Debug)]
pub struct InsertSlot {
    pub(crate) kind: EffectKind,
    effect: EffectBox,
    pub(crate) bypass: bool,
    /// 1 = effect active, 0 = bypassed.
    wet: LinearRamp,
    ramps_with_latency: bool,
    was_bypassed: bool,
    pub(crate) params: [f32; MAX_EFFECT_PARAMS],
    /// Automation over `params` and `bypass`, which stay the knobs' values.
    lanes: LaneSlots<{ MAX_EFFECT_PARAMS + 1 }>,
    /// The key route last applied to this insert; it moves with the insert.
    key: Option<KeyRoute>,
}

/// Static configuration of an insert slot.
#[derive(Clone, Copy, Debug)]
pub struct InsertConfig {
    pub kind: EffectKind,
    pub bypass: bool,
    pub params: [f32; MAX_EFFECT_PARAMS],
}

impl InsertSlot {
    /// Wraps a prepared effect that was configured with `params`.
    #[must_use]
    pub fn new(effect: EffectBox, config: InsertConfig, sample_rate: f32) -> Self {
        let InsertConfig {
            kind,
            bypass,
            params,
        } = config;
        let wet = if bypass { 0.0 } else { 1.0 };
        Self {
            kind,
            ramps_with_latency: effect.0.latency() > 0,
            effect,
            bypass,
            wet: LinearRamp::new(wet, BYPASS_RAMP_S, sample_rate),
            was_bypassed: bypass,
            params,
            lanes: LaneSlots::NEW,
            key: None,
        }
    }

    /// Hands the effect over for retirement.
    pub(crate) fn into_effect(self) -> EffectBox {
        self.effect
    }

    /// Sets the bypass switch. True if it was not set so already.
    pub(crate) fn set_bypass(&mut self, bypass: bool) -> bool {
        let changed = update(&mut self.bypass, bypass);
        self.aim_wet();
        changed
    }

    /// Stores parameter `id` (clamped to its description) and applies it
    /// unless a lane is over it. Unknown ids are ignored. `value` is not NaN.
    /// True if the stored value changed.
    pub(crate) fn set_param(&mut self, id: u16, value: f32) -> bool {
        let Some(desc) = param_descs(self.kind).get(usize::from(id)) else {
            return false;
        };
        let Some(stored) = self.params.get_mut(usize::from(id)) else {
            return false;
        };
        let v = desc.clamp(value);
        let changed = update(stored, v);
        if self.lanes.get(usize::from(id)).is_none() {
            self.effect.0.set_param(id, v);
        }
        changed
    }

    fn accepts_sidechain(&self) -> bool {
        self.effect.0.accepts_sidechain()
    }

    /// Records the key route now in force. Unless `quiet`, a key-taking
    /// effect whose own route changed is reset (PLAN 5.8); any other effect
    /// keeps its tail, e.g. a reverb shifted into a keyed position by a
    /// removed compressor.
    pub(crate) fn apply_key(&mut self, key: Option<KeyRoute>, quiet: bool) {
        if self.key == key {
            return;
        }
        self.key = key;
        if !quiet && self.accepts_sidechain() {
            self.effect.0.reset();
        }
    }

    fn is_parked(&self) -> bool {
        self.wet.is_settled() && self.wet.value() == 0.0
    }

    /// Resets the effect once when it first becomes fully bypassed, so
    /// un-bypassing starts from clean state.
    fn park(&mut self) {
        if !self.was_bypassed {
            self.effect.0.reset();
            self.was_bypassed = true;
        }
    }

    /// Processes `buf` in place. Returns how many non-finite samples the
    /// effect produced (it is reset and the block silenced then).
    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, dry: &mut StereoBuf) -> u32 {
        if self.ramps_with_latency {
            self.wet.snap(self.wet.target());
        }
        if self.is_parked() {
            self.park();
            return 0;
        }
        self.was_bypassed = false;
        let settled = self.wet.is_settled();
        if !settled {
            *dry = *buf;
        }
        self.effect.0.process(buf, ctx, BLOCK);
        let bad = self.guard(buf);
        if !settled {
            self.crossfade(buf, dry);
        }
        bad
    }

    fn guard(&mut self, buf: &mut StereoBuf) -> u32 {
        let bad = count_non_finite(buf);
        if bad > 0 {
            self.effect.0.reset();
            buf.clear();
        }
        bad
    }

    /// `out = dry * (1 - m) + wet * m` with `m` ramping per sample.
    fn crossfade(&mut self, buf: &mut StereoBuf, dry: &StereoBuf) {
        for i in 0..BLOCK {
            let m = self.wet.next_value();
            buf.l[i] = dry.l[i] * (1.0 - m) + buf.l[i] * m;
            buf.r[i] = dry.r[i] * (1.0 - m) + buf.r[i] * m;
        }
        if self.is_parked() {
            self.park();
        }
    }
}

fn count_non_finite(buf: &StereoBuf) -> u32 {
    non_finite_in(&buf.l) + non_finite_in(&buf.r)
}

fn non_finite_in(ch: &[f32; BLOCK]) -> u32 {
    let mut bad = 0;
    for x in ch {
        bad += u32::from(!x.is_finite());
    }
    bad
}

/// Non-finite samples become 0 and the rest is bounded to +-1e4. Returns how
/// many samples were not finite.
pub(crate) fn sanitize(buf: &mut StereoBuf) -> u32 {
    sanitize_channel(&mut buf.l) + sanitize_channel(&mut buf.r)
}

fn sanitize_channel(ch: &mut [f32; BLOCK]) -> u32 {
    let mut bad = 0;
    for x in ch {
        if x.is_finite() {
            *x = x.clamp(-SANITIZE_BOUND, SANITIZE_BOUND);
        } else {
            *x = 0.0;
            bad += 1;
        }
    }
    bad
}

const SANITIZE_BOUND: f32 = 1.0e4;

fn block_rate(sample_rate: f32) -> f32 {
    sample_rate / BLOCK as f32
}

#[derive(Debug, Default, Clone, Copy)]
struct Spans {
    trim: BlockSpan,
    fader: BlockSpan,
    pan_l: BlockSpan,
    pan_r: BlockSpan,
}

/// A channel strip. The master strip holds only inserts; its fader and limiter
/// live in the master chain.
#[derive(Debug)]
pub struct Strip {
    kind: StripKind,
    /// The instrument renders here (tracks); buses sum here (returns, master).
    pub(crate) input: StereoBuf,
    /// Compact: `0..insert_count` are `Some`.
    inserts: [Option<InsertSlot>; MAX_INSERTS],
    insert_count: u8,
    /// Fades over a change of the chain.
    declick: Declick,
    pub(crate) trim_db: f32,
    pub(crate) fader_db: f32,
    pub(crate) pan: f32,
    trim: BlockRamp,
    fader: BlockRamp,
    pan_l: BlockRamp,
    pan_r: BlockRamp,
    spans: Spans,
    pub(crate) mute: bool,
    pub(crate) solo: bool,
    pub(crate) solo_safe: bool,
    mute_gain: LinearRamp,
    /// Automation over trim, fader, pan and send levels, whose fields stay the
    /// knobs' values.
    lanes: LaneSlots<STRIP_SLOTS>,
    pub(crate) sends: [SendState; MAX_RETURNS],
    pub(crate) meter: MeterAcc,
}

impl Strip {
    /// A neutral, settled strip. Allocates: UI thread only.
    #[must_use]
    pub fn new(kind: StripKind, sample_rate: f32) -> Box<Strip> {
        Self::with_init(kind, sample_rate, &StripInit::default(), PanLaw::Zero)
    }

    /// A settled strip in the state `init` describes. Allocates.
    #[must_use]
    pub fn with_init(
        kind: StripKind,
        sample_rate: f32,
        init: &StripInit,
        law: PanLaw,
    ) -> Box<Strip> {
        let br = block_rate(sample_rate);
        let ramp = |v: f32| BlockRamp::new(v, GAIN_SMOOTH_S, br);
        let (gl, gr) = pan_gains(law, init.pan);
        let mut s = Box::new(Strip {
            kind,
            input: StereoBuf::SILENT,
            inserts: std::array::from_fn(|_| None),
            insert_count: 0,
            declick: Declick::new(sample_rate),
            trim_db: clamp_trim_db(init.trim_db),
            fader_db: clamp_level_db(init.fader_db),
            pan: clamp_pan(init.pan),
            trim: ramp(trim_gain(init.trim_db)),
            fader: ramp(fader_gain(init.fader_db)),
            pan_l: ramp(gl),
            pan_r: ramp(gr),
            spans: Spans::default(),
            mute: init.mute,
            solo: init.solo,
            solo_safe: init.solo_safe,
            mute_gain: LinearRamp::new(if init.mute { 0.0 } else { 1.0 }, MUTE_RAMP_S, sample_rate),
            lanes: LaneSlots::NEW,
            sends: std::array::from_fn(|_| SendState::new(sample_rate)),
            meter: MeterAcc::default(),
        });
        for &(slot, level_db, pre) in &init.sends {
            if let Some(send) = s.sends.get_mut(usize::from(slot)) {
                send.snap_level_db(level_db);
                send.snap_pre_fader(pre);
            }
        }
        s
    }

    #[must_use]
    pub fn kind(&self) -> StripKind {
        self.kind
    }

    /// Appends an insert (builder helper, UI thread). False when full.
    pub fn push_insert(&mut self, slot: InsertSlot) -> bool {
        self.add_insert(usize::from(self.insert_count), slot)
            .is_ok()
    }

    /// Goes on from the signal of `old`, the strip this one takes the place
    /// of, so that the change of chain does not step.
    pub(crate) fn take_over(&mut self, old: &Strip) {
        self.declick = old.declick;
        self.declick.arm();
    }

    /// Fades in the inserts of this strip, new between an instrument and the
    /// strip `track` of its track. Before `track` has run nothing was heard,
    /// and an export stays as it is.
    pub(crate) fn fade_in_beside(&mut self, track: &Strip) {
        if track.declick.is_primed() {
            self.declick.arm_from_input();
        }
    }

    pub(crate) fn insert_count(&self) -> usize {
        usize::from(self.insert_count)
    }

    pub(crate) fn inserts(&self) -> impl Iterator<Item = &InsertSlot> {
        self.inserts[..self.insert_count()].iter().flatten()
    }

    /// Puts `slot` at position `at` (clamped to the count); later inserts
    /// shift up. Hands the slot back when the strip is full.
    // By value: a box would be allocated and freed on the audio thread.
    #[allow(clippy::result_large_err)]
    pub(crate) fn add_insert(&mut self, at: usize, slot: InsertSlot) -> Result<(), InsertSlot> {
        let n = self.insert_count();
        if n >= MAX_INSERTS {
            return Err(slot);
        }
        let at = at.min(n);
        self.inserts[n] = Some(slot);
        self.inserts[at..=n].rotate_right(1);
        self.insert_count += 1;
        self.declick.arm();
        Ok(())
    }

    /// Removes the insert at `at`; later inserts shift down.
    pub(crate) fn remove_insert(&mut self, at: usize) -> Option<InsertSlot> {
        let n = self.insert_count();
        if at >= n {
            return None;
        }
        self.inserts[at..n].rotate_left(1);
        self.insert_count -= 1;
        self.declick.arm();
        self.inserts[n - 1].take()
    }

    /// Moves the insert at `from` to position `to`. False when out of range.
    pub(crate) fn move_insert(&mut self, from: usize, to: usize) -> bool {
        let n = self.insert_count();
        if from >= n || to >= n {
            return false;
        }
        if from < to {
            self.inserts[from..=to].rotate_left(1);
        } else {
            self.inserts[to..=from].rotate_right(1);
        }
        self.declick.arm();
        true
    }

    pub(crate) fn insert_mut(&mut self, at: usize) -> Option<&mut InsertSlot> {
        if at >= self.insert_count() {
            return None;
        }
        self.inserts[at].as_mut()
    }

    /// The largest insert gain reduction since the last call, in dB. The
    /// master strip has no meter slot, so the engine reads it from here.
    pub(crate) fn take_insert_gr_db(&mut self) -> f32 {
        self.meter.take_gr_db()
    }

    /// Sets a strip parameter (`strip::*`). Trim, pan and sends are not
    /// available on the master strip. `value` is not NaN. True if the stored
    /// value changed.
    pub(crate) fn set_param(&mut self, param: u16, value: f32) -> bool {
        if self.kind == StripKind::Master {
            return false;
        }
        let changed = match param {
            strip::FADER_DB => update(&mut self.fader_db, clamp_level_db(value)),
            strip::TRIM_DB => update(&mut self.trim_db, clamp_trim_db(value)),
            strip::PAN => update(&mut self.pan, clamp_pan(value)),
            p => return self.set_send_param(p, value),
        };
        if let Some(slot) = lane_slot(param) {
            self.retarget(slot);
        }
        changed
    }

    fn set_send_param(&mut self, param: u16, value: f32) -> bool {
        if !matches!(self.kind, StripKind::Track | StripKind::Channel) {
            return false;
        }
        if let Some(r) = send_index(param, strip::SEND_LEVEL_DB_BASE) {
            let changed = update(&mut self.sends[r].level_db, clamp_level_db(value));
            self.retarget(SEND_SLOT + r);
            return changed;
        }
        if let Some(r) = send_index(param, strip::SEND_PRE_BASE) {
            self.sends[r].set_pre_fader(value != 0.0);
        }
        false
    }

    /// Starts a block: mute target, pan targets for `law`, and this block's
    /// spans of every ramp.
    pub(crate) fn begin_block(&mut self, law: PanLaw, audible: bool) {
        self.mute_gain.set_target(if audible { 1.0 } else { 0.0 });
        let (gl, gr) = pan_gains(law, self.sounding(PAN_SLOT, self.pan));
        self.pan_l.set_target(gl);
        self.pan_r.set_target(gr);
        self.spans = Spans {
            trim: self.trim.next_block(),
            fader: self.fader.next_block(),
            pan_l: self.pan_l.next_block(),
            pan_r: self.pan_r.next_block(),
        };
        for s in &mut self.sends {
            s.span = s.level.next_block();
            s.pre_span = s.pre_mix.next_block();
        }
    }

    /// Puts the pan ramps straight onto `law` (a strip that was built without
    /// knowing the engine's law).
    pub(crate) fn snap_pan(&mut self, law: PanLaw) {
        let (gl, gr) = pan_gains(law, self.sounding(PAN_SLOT, self.pan));
        self.pan_l.snap(gl);
        self.pan_r.snap(gr);
    }

    /// Puts the mute ramp straight onto its settled value.
    pub(crate) fn snap_mute(&mut self, audible: bool) {
        self.mute_gain.snap(if audible { 1.0 } else { 0.0 });
    }

    pub(crate) fn set_mute(&mut self, on: bool) {
        self.mute = on;
    }

    pub(crate) fn set_solo(&mut self, on: bool) {
        self.solo = on;
    }

    pub(crate) fn set_solo_safe(&mut self, on: bool) {
        self.solo_safe = on;
    }

    /// What the sends of this track's channels follow in this block. Call
    /// after [`begin_block`](Self::begin_block) and before
    /// [`process`](Self::process), which consumes the mute ramp this copies.
    pub(crate) fn follow(&self) -> Follow {
        let mut ramp = self.mute_gain;
        let mute: [f32; BLOCK] = std::array::from_fn(|_| ramp.next_value());
        let trim = self.spans.trim.values();
        let fader = self.spans.fader.values();
        let pre: [f32; BLOCK] = std::array::from_fn(|i| trim[i] * mute[i]);
        let post = [self.spans.pan_l, self.spans.pan_r].map(|pan| {
            let pan = pan.values();
            std::array::from_fn(|i| pre[i] * fader[i] * pan[i])
        });
        Follow { pre, post }
    }

    /// Runs the whole chain on `input`: guard, trim, inserts, pre-fader sends,
    /// fader, mute and pan, post-fader sends, meter. A channel strip also
    /// scales its sends by what it `follow`s, and keeps no meter. Returns the
    /// count of non-finite samples the guards replaced.
    pub(crate) fn process(
        &mut self,
        ctx: &ProcessCtx,
        bus: &mut Bus,
        mut sends: Option<Sends>,
    ) -> u32 {
        let mute = self.mute_gains();
        let mut bad = sanitize(&mut self.input);
        scale(&mut self.input, self.spans.trim, self.spans.trim);
        bad += self.run_inserts(ctx, bus);
        bus.write_tap(Tap::PreFader, &self.input);
        if let Some(to) = sends.as_mut() {
            let pre = to
                .follow
                .map_or(mute, |f| std::array::from_fn(|i| mute[i] * f.pre[i]));
            self.add_sends(to.returns, true, Some(&[pre, pre]));
        }
        scale(&mut self.input, self.spans.fader, self.spans.fader);
        bus.write_tap(Tap::PostFader, &self.input);
        self.apply_mute_and_pan(&mute);
        if let Some(to) = sends {
            self.add_sends(to.returns, false, to.follow.map(|f| &f.post));
        }
        if self.kind != StripKind::Channel {
            self.meter.add_block(&self.input.l, &self.input.r);
        }
        bad
    }

    /// Runs the inserts in order on `input` (also the master strip's job).
    pub(crate) fn run_inserts(&mut self, ctx: &ProcessCtx, bus: &mut Bus) -> u32 {
        let Bus {
            dry,
            taps,
            routing,
            index,
        } = bus;
        let mut bad = 0;
        self.declick.keep_input(&self.input);
        for (pos, slot) in self.inserts[..usize::from(self.insert_count)]
            .iter_mut()
            .flatten()
            .enumerate()
        {
            let key = slot
                .accepts_sidechain()
                .then(|| key_for(taps, routing, *index, pos))
                .flatten();
            let ctx = ProcessCtx {
                sidechain: key,
                ..*ctx
            };
            bad += slot.process(&mut self.input, &ctx, dry);
            // Nothing publishes or resets a channel's meter.
            if self.kind != StripKind::Channel
                && let Some(gr) = slot.effect.0.meter()
            {
                self.meter.note_gr_db(gr);
            }
        }
        self.declick.apply(&mut self.input);
        bad
    }

    fn mute_gains(&mut self) -> [f32; BLOCK] {
        std::array::from_fn(|_| self.mute_gain.next_value())
    }

    fn apply_mute_and_pan(&mut self, mute: &[f32; BLOCK]) {
        let (pan_l, pan_r) = (self.spans.pan_l.values(), self.spans.pan_r.values());
        for ((x, &m), g) in self.input.l.iter_mut().zip(mute).zip(pan_l) {
            *x *= m * g;
        }
        for ((x, &m), g) in self.input.r.iter_mut().zip(mute).zip(pan_r) {
            *x *= m * g;
        }
    }

    /// Adds the sends of one position (pre or post fader) into the returns.
    fn add_sends(&self, returns: &mut ReturnBank, pre: bool, factors: Option<&Sides>) {
        for (send, ret) in self.sends.iter().zip(returns.iter_mut()) {
            let (Some(gain), Some(ret)) = (send.tap_gain(pre), ret.as_deref_mut()) else {
                continue;
            };
            add_scaled(&mut ret.input, &self.input, gain, factors);
        }
    }

    /// Adds this strip's `input` into `dst` (the master bus).
    pub(crate) fn add_into(&self, dst: &mut StereoBuf) {
        for i in 0..BLOCK {
            dst.l[i] += self.input.l[i];
            dst.r[i] += self.input.r[i];
        }
    }
}

/// Multiplies each channel by its span.
fn scale(buf: &mut StereoBuf, left: BlockSpan, right: BlockSpan) {
    scale_channel(&mut buf.l, left);
    scale_channel(&mut buf.r, right);
}

fn scale_channel(ch: &mut [f32; BLOCK], span: BlockSpan) {
    if span.is_flat() {
        let g = span.end;
        for x in ch {
            *x *= g;
        }
    } else {
        for (x, g) in ch.iter_mut().zip(span.values()) {
            *x *= g;
        }
    }
}

fn add_scaled(dst: &mut StereoBuf, src: &StereoBuf, gain: [f32; BLOCK], factors: Option<&Sides>) {
    let side = |i: usize| match factors {
        Some(f) => std::array::from_fn(|k| gain[k] * f[i][k]),
        None => gain,
    };
    add_channel(&mut dst.l, &src.l, &side(0));
    add_channel(&mut dst.r, &src.r, &side(1));
}

fn add_channel(dst: &mut [f32; BLOCK], src: &[f32; BLOCK], gain: &[f32; BLOCK]) {
    for ((d, &s), &g) in dst.iter_mut().zip(src).zip(gain) {
        *d += s * g;
    }
}
