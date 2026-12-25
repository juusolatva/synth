//! The real compressor on key taps (PLAN.md 5.8): ducking, taps, processing
//! order, route changes and the gain reduction published to the meters.

mod common;

use common::mixer_util::*;
use common::rig::*;
use dsp::dynamics::{Curve, reduction_db};
use engine::mixer::{StripInit, StripRef};
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, Engine, EngineHandle};
use project::ids::{Slot as SlotId, TrackId};
use project::model::{
    EffectKind, InsertModel, Output, Project, SidechainModel, StripModel, Tap, Track,
};
use project::routing::{KeyRoute, MASTER_INDEX, RETURN_BASE, RoutingTable, build_routing};

/// Hard knee, so the settled reduction of a DC key is exact.
const COMP: [(&str, f32); 5] = [
    ("threshold_db", -30.0),
    ("ratio", 6.0),
    ("knee_db", 0.0),
    ("attack_ms", 0.1),
    ("release_ms", 10.0),
];
const KEY_LEVEL: f32 = 0.5;
/// Below the threshold, so only a key can make the compressor act.
const BODY_LEVEL: f32 = 0.02;

/// The settled output of the body (level `BODY_LEVEL`) under a DC key of
/// linear level `key`.
fn ducked(key: f32) -> f32 {
    let curve = Curve {
        threshold_db: -30.0,
        ratio: 6.0,
        knee_db: 0.0,
    };
    let gr_db = reduction_db(20.0 * key.log10(), curve);
    BODY_LEVEL * dsp::db::db_to_gain(-gr_db)
}

fn close(got: f32, want: f32) {
    assert!(
        (got - want).abs() < 1e-4 + 0.01 * want,
        "got {got}, want {want}"
    );
}

/// A source (track 0, DC `KEY_LEVEL`) and a body (track 1, DC `BODY_LEVEL`,
/// real compressor). `table` and `extra` are applied after the setup batch.
struct Duck {
    tap: Tap,
    source: StripInit,
    key_only: bool,
    extra: Vec<Command>,
}

impl Default for Duck {
    fn default() -> Self {
        Self {
            tap: Tap::PreFader,
            source: neutral(),
            key_only: true,
            extra: Vec::new(),
        }
    }
}

/// The master peak once the rig has settled.
fn duck_peak(d: Duck) -> f32 {
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &d.source),
            dc_cmd(0, KEY_LEVEL),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, BODY_LEVEL),
            real_insert(StripRef::Track(1), 0, EffectKind::Compressor, &COMP),
        ],
    );
    let mut table = key_table(0, d.tap, 1, &[0, 1]);
    if d.key_only {
        table.outputs[0] = Output::None;
    }
    send_batch(&mut h, vec![Command::SetRouting(table)]);
    send(&mut h, d.extra);
    measure(&mut e, &h).peak_l
}

#[test]
fn real_compressor_ducks_with_muted_source() {
    let muted = Duck {
        key_only: false,
        extra: vec![mute(SlotId(0))],
        ..Duck::default()
    };
    // The source is routed to the master and muted: only the ducked body is heard.
    close(duck_peak(muted), ducked(KEY_LEVEL));
}

#[test]
fn real_compressor_ducks_with_nonsoloed_source() {
    let soloed_body = Duck {
        key_only: false,
        extra: vec![solo(SlotId(1))],
        ..Duck::default()
    };
    close(duck_peak(soloed_body), ducked(KEY_LEVEL));
}

#[test]
fn soloed_key_only_track_leaves_others_audible() {
    let soloed_key = Duck {
        extra: vec![solo(SlotId(0))],
        ..Duck::default()
    };
    close(duck_peak(soloed_key), ducked(KEY_LEVEL));
}

#[test]
fn post_fader_tap_follows_fader_not_mute() {
    let source = StripInit {
        fader_db: -20.0,
        ..neutral()
    };
    let post = |extra| Duck {
        tap: Tap::PostFader,
        source: source.clone(),
        extra,
        ..Duck::default()
    };
    let faded = KEY_LEVEL * dsp::db::db_to_gain(-20.0);
    close(duck_peak(post(vec![])), ducked(faded));
    close(duck_peak(post(vec![mute(SlotId(0))])), ducked(faded));
}

#[test]
fn pre_fader_tap_ignores_fader() {
    let source = StripInit {
        fader_db: -20.0,
        ..neutral()
    };
    let pre = Duck {
        source,
        ..Duck::default()
    };
    close(duck_peak(pre), ducked(KEY_LEVEL));
}

/// Track 0 (key-only DC key) and track 1 (key-only body) with `table`; the
/// body reaches the master only through return 0 (post-fader send, 0 dB).
fn return_rig(table: Box<RoutingTable>, insert_on: StripRef) -> f32 {
    let (mut e, mut h) = bare();
    let body = with_send(SendSpec {
        slot: 0,
        level_db: 0.0,
        pre: false,
    });
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &neutral()),
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, KEY_LEVEL),
            strip_cmd(StripRef::Track(1), &body),
            dc_cmd(1, BODY_LEVEL),
            real_insert(insert_on, 0, EffectKind::Compressor, &COMP),
            Command::SetRouting(table),
        ],
    );
    measure(&mut e, &h).peak_l
}

fn key_only_pair(strip_index: usize) -> Box<RoutingTable> {
    let key = KeyRoute {
        src: 0,
        tap: Tap::PreFader,
    };
    let mut table = key_table_at(strip_index, key, &[0, 1]);
    table.outputs[0] = Output::None;
    table.outputs[1] = Output::None;
    table
}

#[test]
fn return_compressor_keyed_by_track() {
    let peak = return_rig(key_only_pair(RETURN_BASE), StripRef::Return(0));
    close(peak, ducked(KEY_LEVEL));
}

#[test]
fn master_compressor_keyed_by_track() {
    let (mut e, mut h) = bare();
    let mut table = key_only_pair(MASTER_INDEX);
    table.outputs[1] = Output::Master;
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, KEY_LEVEL),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, BODY_LEVEL),
            real_insert(StripRef::Master, 0, EffectKind::Compressor, &COMP),
            Command::SetRouting(table),
        ],
    );
    close(measure(&mut e, &h).peak_l, ducked(KEY_LEVEL));
}

fn keyed_comp(tap: Tap) -> InsertModel {
    InsertModel {
        kind: EffectKind::Compressor,
        params: COMP.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        sidechain: Some(SidechainModel {
            track: TrackId(1),
            tap,
        }),
        ..InsertModel::default()
    }
}

/// Track id 1 (slot 0) is a key-only source; each entry of `bodies` is a
/// body track (id n + 2, slot n + 1) with those inserts.
fn keyed_project(bodies: Vec<Vec<InsertModel>>) -> Project {
    let mut p = Project::default();
    let source = StripModel {
        output: Output::None,
        ..StripModel::default()
    };
    p.tracks.push(Track {
        id: TrackId(1),
        slot: SlotId(0),
        strip: source,
        ..Track::default()
    });
    for (n, inserts) in (0u8..).zip(bodies) {
        p.tracks.push(Track {
            id: TrackId(u32::from(n) + 2),
            slot: SlotId(n + 1),
            strip: StripModel {
                inserts,
                ..StripModel::default()
            },
            ..Track::default()
        });
    }
    p.recompute_next_id();
    p
}

fn insert_cmd(strip: StripRef, slot: u8, model: &InsertModel) -> Command {
    Command::InsertEffect(engine::build::insert_swap(SR, strip, slot, model))
}

fn table_of(p: &Project) -> Command {
    Command::SetRouting(build_routing(p).expect("valid routing"))
}

/// Source and body DC tracks, the body (track 1) holding `inserts`.
fn body_rig(inserts: &[InsertModel], table: Command) -> (Engine, EngineHandle) {
    let (e, mut h) = bare();
    let mut cmds = vec![
        strip_cmd(StripRef::Track(0), &neutral()),
        dc_cmd(0, KEY_LEVEL),
        strip_cmd(StripRef::Track(1), &neutral()),
        dc_cmd(1, BODY_LEVEL),
    ];
    cmds.extend(
        (0u8..)
            .zip(inserts)
            .map(|(i, m)| insert_cmd(StripRef::Track(1), i, m)),
    );
    cmds.push(table);
    send_batch(&mut h, cmds);
    (e, h)
}

#[test]
fn move_insert_moves_the_key() {
    let eq = InsertModel::default();
    let comp = keyed_comp(Tap::PreFader);
    let before = keyed_project(vec![vec![eq.clone(), comp.clone()]]);
    let after = keyed_project(vec![vec![comp.clone(), eq.clone()]]);
    let mv = Command::MoveInsert {
        strip: StripRef::Track(1),
        from: 1,
        to: 0,
    };
    let (mut e, mut h) = body_rig(&[eq, comp], table_of(&before));
    close(measure(&mut e, &h).peak_l, ducked(KEY_LEVEL));
    // The key lives at an insert position: until the table follows, the
    // moved compressor has no key (and the body is under its threshold).
    send(&mut h, vec![mv]);
    close(measure(&mut e, &h).peak_l, BODY_LEVEL);
    send(&mut h, vec![table_of(&after)]);
    close(measure(&mut e, &h).peak_l, ducked(KEY_LEVEL));
}

/// Moving a settled keyed compressor past an Eq keeps its key, so it keeps
/// its gain reduction (a slow attack would make a reset audible as a jump).
#[test]
fn moving_a_keyed_compressor_keeps_its_gain_reduction() {
    let mut comp = keyed_comp(Tap::PreFader);
    for (k, v) in [("attack_ms", 200.0), ("release_ms", 2000.0)] {
        comp.params.insert(k.to_owned(), v);
    }
    let eq = InsertModel::default();
    let before = keyed_project(vec![vec![eq.clone(), comp.clone()]]);
    let after = keyed_project(vec![vec![comp.clone(), eq.clone()]]);
    let mv = Command::MoveInsert {
        strip: StripRef::Track(1),
        from: 1,
        to: 0,
    };
    let (mut e, mut h) = body_rig(&[eq, comp], table_of(&before));
    render_blocks(&mut e, 400);
    gr_of(&h, 1);
    render_blocks(&mut e, 4);
    let settled = gr_of(&h, 1);
    assert!(settled > 10.0, "settled gr {settled}");
    send(&mut h, vec![mv, table_of(&after)]);
    render_blocks(&mut e, 4);
    let kept = gr_of(&h, 1);
    assert!(kept > settled - 1.0, "the move reset the detector: {kept}");
}

/// A table that changes the moved compressor's own key still resets it.
#[test]
fn moving_a_keyed_compressor_to_another_key_resets_it() {
    let mut comp = keyed_comp(Tap::PreFader);
    for (k, v) in [("attack_ms", 200.0), ("release_ms", 2000.0)] {
        comp.params.insert(k.to_owned(), v);
    }
    let eq = InsertModel::default();
    let before = keyed_project(vec![vec![eq.clone(), comp.clone()]]);
    let mut after = build_routing(&keyed_project(vec![vec![comp.clone(), eq.clone()]])).unwrap();
    after.keys.fill(None);
    let mv = Command::MoveInsert {
        strip: StripRef::Track(1),
        from: 1,
        to: 0,
    };
    let (mut e, mut h) = body_rig(&[eq, comp], table_of(&before));
    render_blocks(&mut e, 400);
    gr_of(&h, 1);
    render_blocks(&mut e, 4);
    assert!(gr_of(&h, 1) > 10.0);
    send(&mut h, vec![mv, Command::SetRouting(after)]);
    render_blocks(&mut e, 4);
    assert!(gr_of(&h, 1) < 1.0, "key removed: detector reset");
}

#[test]
fn remove_insert_clears_the_key() {
    let comp = keyed_comp(Tap::PreFader);
    let table = table_of(&keyed_project(vec![vec![comp.clone()]]));
    let (mut e, mut h) = body_rig(&[comp], table);
    close(measure(&mut e, &h).peak_l, ducked(KEY_LEVEL));
    let bare_body = keyed_project(vec![vec![]]);
    let table = build_routing(&bare_body).expect("valid routing");
    assert!(table.keys.iter().all(Option::is_none));
    let plain = InsertModel {
        kind: EffectKind::Compressor,
        params: COMP.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    };
    send(
        &mut h,
        vec![
            Command::RemoveInsert {
                strip: StripRef::Track(1),
                slot: 0,
            },
            Command::SetRouting(table),
            insert_cmd(StripRef::Track(1), 0, &plain),
        ],
    );
    close(measure(&mut e, &h).peak_l, BODY_LEVEL);
}

/// A reverb (or delay) that a removed keyed compressor shifts into the keyed
/// position keeps its tail when the key entry there changes (PLAN 5.8: only
/// a key-taking insert is reset).
#[test]
fn removing_a_keyed_compressor_keeps_the_neighbours_tail() {
    let comp = keyed_comp(Tap::PreFader);
    let no_keys = build_routing(&keyed_project(vec![vec![]])).expect("valid routing");
    for (kind, params) in [
        (
            EffectKind::Reverb,
            [("size", 0.0), ("wet", 1.0), ("dry", 0.0)],
        ),
        (
            EffectKind::Delay,
            [("time_ms", 20.0), ("feedback", 0.5), ("mix", 1.0)],
        ),
    ] {
        let tail = InsertModel {
            kind,
            params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
            ..InsertModel::default()
        };
        let before = keyed_project(vec![vec![comp.clone(), tail.clone()]]);
        let (mut e, mut h) = body_rig(&[comp.clone(), tail], table_of(&before));
        render_blocks(&mut e, 199);
        let settled = left(&render_blocks(&mut e, 1));
        assert!(settled.iter().all(|&x| x != 0.0), "{kind:?} rings");
        let remove = Command::RemoveInsert {
            strip: StripRef::Track(1),
            slot: 0,
        };
        send(&mut h, vec![remove, Command::SetRouting(no_keys.clone())]);
        let after = left(&render_blocks(&mut e, 8));
        assert!(after.iter().all(|&x| x != 0.0), "{kind:?} kept its tail");
    }
}

#[test]
fn routing_naming_unbuilt_strip_gives_silent_key_no_panic() {
    let (mut e, mut h) = bare();
    let mut table = key_table(5, Tap::PreFader, 1, &[5, 1]);
    table.outputs[5] = Output::None;
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, BODY_LEVEL),
            real_insert(StripRef::Track(1), 0, EffectKind::Compressor, &COMP),
            Command::SetRouting(table),
        ],
    );
    close(measure(&mut e, &h).peak_l, BODY_LEVEL);
}

#[test]
fn unrouted_compressor_equals_internal_detector() {
    // A hot body: the compressor acts on its own input when unrouted, and
    // keyed by a copy of that input (pre-fader tap of an equal source).
    let render = |keyed: bool| {
        let (mut e, mut h) = bare();
        let mut cmds = vec![
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, KEY_LEVEL),
            real_insert(StripRef::Track(1), 0, EffectKind::Compressor, &COMP),
        ];
        if keyed {
            let mut table = key_table(0, Tap::PreFader, 1, &[0, 1]);
            table.outputs[0] = Output::None;
            cmds.extend([
                strip_cmd(StripRef::Track(0), &neutral()),
                dc_cmd(0, KEY_LEVEL),
                Command::SetRouting(table),
            ]);
        }
        send_batch(&mut h, cmds);
        render_blocks(&mut e, 300)
    };
    let (own, keyed) = (render(false), render(true));
    assert!(own.iter().any(|&x| x.abs() > 0.001 && x < KEY_LEVEL * 0.9));
    let worst = own.iter().zip(&keyed).map(|(a, b)| (a - b).abs());
    assert!(worst.fold(0.0, f32::max) < 1e-6);
}

/// Three synth tracks: a key-only source and two bodies keyed from it.
fn synth_rig(order: &[u8]) -> Vec<f32> {
    let comp = keyed_comp(Tap::PreFader);
    let project = keyed_project(vec![vec![comp.clone()], vec![comp.clone()]]);
    let mut table = build_routing(&project).expect("valid routing");
    table.order[..order.len()].copy_from_slice(order);
    let (mut e, mut h) = bare();
    let mut cmds = Vec::new();
    for t in 0..3u8 {
        cmds.push(strip_cmd(StripRef::Track(t), &neutral()));
        cmds.push(instrument_cmd(
            t,
            SynthInstrument::new(SRF, SynthPatch::default()),
        ));
        cmds.push(Command::NoteOn {
            track: t,
            pitch: 40 + 12 * t,
            vel: 110,
        });
    }
    for t in 1..3u8 {
        cmds.push(insert_cmd(StripRef::Track(t), 0, &comp));
    }
    cmds.push(Command::SetRouting(table));
    send_batch(&mut h, cmds);
    render_blocks(&mut e, 300)
}

#[test]
fn any_two_valid_orders_match_within_1e_6() {
    let (a, b) = (synth_rig(&[0, 1, 2]), synth_rig(&[0, 2, 1]));
    assert!(a.iter().any(|&x| x.abs() > 0.01));
    let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs());
    assert!(worst.fold(0.0, f32::max) < 1e-6);
}

#[test]
fn repeated_renders_bit_identical() {
    let (a, b) = (synth_rig(&[0, 1, 2]), synth_rig(&[0, 1, 2]));
    assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
}

fn gr_of(h: &EngineHandle, track: usize) -> f32 {
    h.shared.meters.track(track).take().gr_db
}

#[test]
fn kick_ducks_bass_gr_published_to_meter() {
    let table = build_routing(&keyed_project(vec![vec![keyed_comp(Tap::PreFader)]]));
    let (mut e, mut h) = body_rig(
        &[keyed_comp(Tap::PreFader)],
        Command::SetRouting(table.unwrap()),
    );
    render_blocks(&mut e, 60);
    gr_of(&h, 1);
    render_blocks(&mut e, 4);
    assert!(gr_of(&h, 1) > 3.0, "the kick ducks the bass");
    send(&mut h, vec![dc_cmd(0, 0.0)]);
    render_blocks(&mut e, 400);
    gr_of(&h, 1);
    render_blocks(&mut e, 4);
    assert_eq!(gr_of(&h, 1), 0.0, "no key, no reduction");
}

/// A body whose compressor has a 2 s release, keyed by track 0 (loud) and
/// then re-keyed by `table`; returns the strip's gr over the next two blocks.
fn gr_after_table(table: Box<RoutingTable>) -> f32 {
    let (mut e, mut h) = bare();
    let mut first = key_table(0, Tap::PreFader, 1, &[0, 1, 2]);
    first.outputs[0] = Output::None;
    let slow = [
        ("threshold_db", -30.0),
        ("ratio", 6.0),
        ("release_ms", 2000.0),
    ];
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, KEY_LEVEL),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, BODY_LEVEL),
            strip_cmd(StripRef::Track(2), &neutral()),
            dc_cmd(2, 0.0),
            real_insert(StripRef::Track(1), 0, EffectKind::Compressor, &slow),
            Command::SetRouting(first),
        ],
    );
    render_blocks(&mut e, 100);
    assert!(gr_of(&h, 1) > 10.0, "the loud key reduces");
    send(&mut h, vec![Command::SetRouting(table)]);
    render_blocks(&mut e, 2);
    gr_of(&h, 1)
}

#[test]
fn route_change_resets_detector() {
    let table = |src: u8| {
        let order = if src == 0 { [0, 1, 2] } else { [0, 2, 1] };
        let mut t = key_table(src, Tap::PreFader, 1, &order);
        t.outputs[0] = Output::None;
        t.outputs[2] = Output::None;
        t
    };
    // The same route: the detector keeps its state and its long release.
    assert!(gr_after_table(table(0)) > 10.0);
    // Another source (silent): reset, so nothing is left to release.
    assert_eq!(gr_after_table(table(2)), 0.0);
}

#[test]
fn master_compressor_gr_is_published() {
    let (mut e, mut h) = bare();
    let mut table = key_only_pair(MASTER_INDEX);
    table.outputs[1] = Output::Master;
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, KEY_LEVEL),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, BODY_LEVEL),
            real_insert(StripRef::Master, 0, EffectKind::Compressor, &COMP),
            Command::SetRouting(table),
        ],
    );
    render_blocks(&mut e, 60);
    h.shared.meters.master().take();
    render_blocks(&mut e, 4);
    let gr = h.shared.meters.master().take().gr_db;
    assert!(gr > 10.0, "the master compressor's reduction shows: {gr}");
    send(
        &mut h,
        vec![Command::RemoveInsert {
            strip: StripRef::Master,
            slot: 0,
        }],
    );
    render_blocks(&mut e, 4);
    h.shared.meters.master().take();
    render_blocks(&mut e, 4);
    assert_eq!(h.shared.meters.master().take().gr_db, 0.0);
}

#[test]
fn all_effects_report_zero_latency_via_create() {
    for kind in [
        EffectKind::Eq,
        EffectKind::Filter,
        EffectKind::Compressor,
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Drive,
        EffectKind::Cabinet,
        EffectKind::Chorus,
        EffectKind::Phaser,
        EffectKind::Tremolo,
    ] {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            assert_eq!(engine::effects::create(kind, sr).latency(), 0, "{kind:?}");
        }
    }
}
