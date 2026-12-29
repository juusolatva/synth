//! A small mixer test rig: test instruments and effects, and builders for the
//! strip commands.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use dsp::pan::PanLaw;
use dsp::{BLOCK, StereoBuf};
use engine::crash::CrashBank;
use engine::mixer::{
    EffectBox, InsertSwap, InstrumentBox, InstrumentSwap, Strip, StripInit, StripKind, StripRef,
    StripSwap,
};
use engine::synth::{SynthPatch, compile_patch};
use engine::{
    Command, Effect, Engine, EngineConfig, EngineHandle, Instrument, MeterReading, NoteEvent,
    PadPatchSwap, ProcessCtx, TimedEvent,
};
use project::ids::synth::pad_param;
use project::ids::{KitId, MAX_INSERTS, ParamId, PatchId, StripId, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, KitSpec, Output, PadSource, PadSpec, Project, Tap,
    Track,
};
use project::patch::{PatchSpec, presets};
use project::routing::{KeyRoute, RoutingTable, TRACK_BASE};

pub const SR: u32 = 48_000;
pub const SRF: f32 = SR as f32;

/// Calculates the crash buffers of [`SR`] and keeps them for the whole test
/// binary. Call before a crash is to be heard outside an offline render.
pub fn hold_crash_bank() {
    static BANK: LazyLock<Arc<CrashBank>> = LazyLock::new(|| engine::crash::prepare_blocking(SR));
    LazyLock::force(&BANK);
}

/// Adds a fixed DC level to both channels.
#[derive(Debug)]
pub struct ConstInstrument {
    pub level: f32,
}

impl Instrument for ConstInstrument {
    fn set_param(&mut self, _id: project::ids::ParamId, _value: f32) {}
    fn render(&mut self, _events: &[TimedEvent], out: &mut StereoBuf) {
        for i in 0..BLOCK {
            out.l[i] += self.level;
            out.r[i] += self.level;
        }
    }
    fn handle(&mut self, _event: NoteEvent) {}
    fn all_notes_off(&mut self) {}
}

/// Silent; logs every event it is given.
#[derive(Debug)]
pub struct RecordingInstrument {
    pub log: Arc<Mutex<Vec<NoteEvent>>>,
}

impl Instrument for RecordingInstrument {
    fn set_param(&mut self, _id: project::ids::ParamId, _value: f32) {}
    fn render(&mut self, events: &[TimedEvent], _out: &mut StereoBuf) {
        self.log
            .lock()
            .unwrap()
            .extend(events.iter().map(|e| e.event));
    }
    fn handle(&mut self, event: NoteEvent) {
        self.log.lock().unwrap().push(event);
    }
    fn all_notes_off(&mut self) {}
}

/// Adds a fixed DC level to the buffer and counts `process` calls.
#[derive(Debug)]
pub struct DcEffect {
    pub level: f32,
    pub calls: Arc<AtomicUsize>,
}

impl Effect for DcEffect {
    fn prepare(&mut self, _sr: f32, _max_block: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _id: u16, _v: f32) {}
    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        for i in 0..n {
            buf.l[i] += self.level;
            buf.r[i] += self.level;
        }
    }
}

/// Adds the key signal (`ctx.sidechain`) to the buffer; silent key when none.
#[derive(Debug)]
pub struct KeyedAdd;

impl Effect for KeyedAdd {
    fn prepare(&mut self, _sr: f32, _max_block: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _id: u16, _v: f32) {}
    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        if let Some(key) = ctx.sidechain {
            for i in 0..n {
                buf.l[i] += key.l[i];
                buf.r[i] += key.r[i];
            }
        }
    }
    fn accepts_sidechain(&self) -> bool {
        true
    }
}

pub fn keyed_insert(strip: StripRef, slot: u8) -> Command {
    Command::InsertEffect(Box::new(InsertSwap {
        strip,
        slot,
        kind: EffectKind::Compressor,
        bypass: false,
        params: [f32::NAN; 16],
        effect: Some(EffectBox(Box::new(KeyedAdd))),
    }))
}

/// A real effect of `kind` with `params` (stable key, value), built the way
/// the UI builds it (`engine::build::insert_swap`).
pub fn real_insert(strip: StripRef, slot: u8, kind: EffectKind, params: &[(&str, f32)]) -> Command {
    let model = InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    };
    Command::InsertEffect(engine::build::insert_swap(SR, strip, slot, &model))
}

/// A table where insert 0 of track `dst` keys from track `src` at `tap`,
/// processing `order` (empty = ascending slots), `src` key-only when asked.
pub fn key_table(src: u8, tap: Tap, dst: usize, order: &[u8]) -> Box<RoutingTable> {
    key_table_at(TRACK_BASE + dst, KeyRoute { src, tap }, order)
}

/// A table where insert 0 of the strip at routing index `strip_index`
/// (`TRACK_BASE + slot`, `RETURN_BASE + slot` or `MASTER_INDEX`) takes `key`.
pub fn key_table_at(strip_index: usize, key: KeyRoute, order: &[u8]) -> Box<RoutingTable> {
    let (src, tap) = (key.src, key.tap);
    let mut t = Box::<RoutingTable>::default();
    t.keys[strip_index * MAX_INSERTS] = Some(key);
    match tap {
        Tap::PreFader => t.tapped_pre |= 1 << src,
        Tap::PostFader => t.tapped_post |= 1 << src,
    }
    t.order[..order.len()].copy_from_slice(order);
    t.order_len = order.len() as u8;
    t
}

/// An engine with no strips and no instruments.
pub fn bare() -> (Engine, EngineHandle) {
    Engine::bare(EngineConfig { sample_rate: SR })
}

pub fn kind_of(target: StripRef) -> StripKind {
    match target {
        StripRef::Track(_) => StripKind::Track,
        StripRef::Return(_) => StripKind::Return,
        StripRef::Master => StripKind::Master,
        StripRef::Sub { .. } => StripKind::Channel,
    }
}

pub fn strip_cmd(target: StripRef, init: &StripInit) -> Command {
    let strip = Strip::with_init(kind_of(target), SRF, init, PanLaw::Zero);
    Command::AddStrip(Box::new(StripSwap {
        target,
        strip: Some(strip),
    }))
}

pub fn instrument_cmd(track: u8, instrument: impl Instrument + 'static) -> Command {
    Command::SetInstrument(Box::new(InstrumentSwap {
        track,
        patch: None,
        instrument: Some(InstrumentBox(Box::new(instrument))),
    }))
}

pub fn dc_cmd(track: u8, level: f32) -> Command {
    instrument_cmd(track, ConstInstrument { level })
}

/// The stub's saved params: the defaults of the kind it poses as, so the
/// reported state has no NaN holes (NaN never compares equal).
fn stub_params(kind: EffectKind) -> [f32; 16] {
    let mut params = [f32::NAN; 16];
    for (p, d) in params.iter_mut().zip(engine::effects::param_descs(kind)) {
        *p = d.default;
    }
    params
}

pub fn dc_insert(strip: StripRef, slot: u8, level: f32, calls: &Arc<AtomicUsize>) -> Command {
    let effect = DcEffect {
        level,
        calls: Arc::clone(calls),
    };
    stub_insert(strip, slot, effect)
}

/// `effect` in an insert slot, posing as a Drive.
pub fn stub_insert(strip: StripRef, slot: u8, effect: impl Effect + 'static) -> Command {
    Command::InsertEffect(Box::new(InsertSwap {
        strip,
        slot,
        kind: EffectKind::Drive,
        bypass: false,
        params: stub_params(EffectKind::Drive),
        effect: Some(EffectBox(Box::new(effect))),
    }))
}

/// A routing table with the given tracks key-only.
pub fn routing_with_key_only(tracks: &[usize]) -> Command {
    let mut table = RoutingTable::default();
    for &t in tracks {
        table.outputs[t] = Output::None;
    }
    Command::SetRouting(Box::new(table))
}

/// Sends `cmds` as one batch.
pub fn send_batch(handle: &mut EngineHandle, cmds: Vec<Command>) {
    let mut all = vec![Command::BatchBegin];
    all.extend(cmds);
    all.push(Command::BatchEnd);
    handle.send_batch(all).expect("the batch fits");
}

pub fn send(handle: &mut EngineHandle, cmds: Vec<Command>) {
    for c in cmds {
        handle.send(c).expect("the queue has room");
    }
}

/// Renders `n` blocks of 64 frames; interleaved.
pub fn render_blocks(engine: &mut Engine, n: usize) -> Vec<f32> {
    engine::offline::render(engine, n * BLOCK, BLOCK)
}

/// Lets ramps and the limiter settle, then reads the master peak of four
/// further blocks.
pub fn measure(engine: &mut Engine, handle: &EngineHandle) -> MeterReading {
    render_blocks(engine, 40);
    handle.shared.meters.master().take();
    render_blocks(engine, 4);
    handle.shared.meters.master().take()
}

pub fn neutral() -> StripInit {
    StripInit::default()
}

pub fn left(out: &[f32]) -> Vec<f32> {
    out.iter().step_by(2).copied().collect()
}

pub fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The notes the pads of the test kit sit on, in the factory kit's order
/// (Kick, Snare, the two hi-hats, Crash): the kit's ride is left out. `song_a`
/// plays the first four.
const TEST_PAD_NOTES: [u8; 5] = [60, 62, 64, 65, 67];
const TEST_KIT: KitId = KitId(100);
const TEST_TRACK: TrackId = TrackId(101);

/// A project with one track in slot 0 playing `instrument`: the factory drum
/// kit on [`TEST_PAD_NOTES`], or the factory synth preset at `Synth(id)`
/// (patch `id` is preset `id - 1`, as in the kit's own patches).
pub fn drum_project(instrument: InstrumentRef) -> Project {
    let mut project = Project::default();
    let presets = presets::factory();
    project.patches = (1..)
        .zip(presets)
        .map(|(id, patch)| PatchSpec {
            id: PatchId(id),
            ..patch
        })
        .collect();
    let pads = presets::basic_kit()
        .into_iter()
        .zip(TEST_PAD_NOTES)
        .map(|((pad, preset), note)| {
            let patch = project.patches.iter().find(|p| p.name == preset.name);
            PadSpec {
                note,
                source: PadSource::Patch(patch.expect("a factory preset").id),
                ..pad
            }
        })
        .collect();
    project.drum_kits.push(KitSpec {
        id: TEST_KIT,
        name: presets::BASIC_KIT_NAME.to_owned(),
        pads,
    });
    project.tracks.push(Track {
        id: TEST_TRACK,
        instrument,
        ..Track::default()
    });
    project
}

/// `SetInstrument` for that track, built from a project snapshot the way the
/// UI builds it.
pub fn snapshot_cmd(instrument: InstrumentRef) -> Command {
    let project = drum_project(instrument);
    let snapshot = project
        .strip_snapshot(StripId::Track(TEST_TRACK))
        .expect("the track is there");
    let swap = engine::build::instrument_swap(&snapshot, SR);
    Command::SetInstrument(swap.expect("a track has an instrument"))
}

/// The instrument reference of the test kit.
pub fn kit_drums() -> InstrumentRef {
    InstrumentRef::DrumKit(TEST_KIT)
}

/// The drum kit, on track slot 0.
pub fn kit_cmd() -> Command {
    snapshot_cmd(kit_drums())
}

/// The synth playing factory preset `index`, on track slot 0, and its patch.
pub fn preset_synth(index: u32) -> (Command, SynthPatch) {
    let patch = compile_patch(&presets::factory()[index as usize]);
    let synth = InstrumentRef::Synth(PatchId(index + 1));
    (snapshot_cmd(synth), patch)
}

/// The compiled patch the test kit's pad plays.
pub fn pad_preset(Pad(pad): Pad) -> SynthPatch {
    compile_patch(&presets::basic_kit()[usize::from(pad)].1)
}

/// A patch of the calculated crash, for tests that play one.
pub fn crash_patch() -> SynthPatch {
    compile_patch(&crash_spec(PatchId(1)))
}

/// The factory Crash, the calculated cymbal, as patch `id`.
pub fn crash_spec(id: PatchId) -> PatchSpec {
    let crash = presets::factory().into_iter().find(|p| p.name == "Crash");
    PatchSpec {
        id,
        ..crash.expect("a factory preset")
    }
}

/// A pad of that kit, by position.
#[derive(Clone, Copy)]
pub struct Pad(pub u8);

pub fn pad_patch_cmd(Pad(pad): Pad, patch: SynthPatch) -> Command {
    Command::SetPadPatch(Box::new(PadPatchSwap {
        track: 0,
        pad,
        patch,
    }))
}

/// Sets one synth parameter, `(index, value)`, of a pad.
pub fn pad_param_cmd(Pad(pad): Pad, (index, value): (u16, f32)) -> Command {
    Command::SetParam {
        id: ParamId::synth(0, pad_param(pad, index)),
        value,
    }
}
