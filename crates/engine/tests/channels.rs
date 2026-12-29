//! Instrument channels (M13b, PLAN.md 5.1): the strip of one drum pad or synth
//! between the instrument and its track. Every setup goes through the builders
//! the UI and the offline render use.

mod common;

use common::rig::{
    bare, drum_project, hold_crash_bank, kit_drums, max_step, render_blocks, routing_with_key_only,
    send_batch,
};
use engine::mixer::StripRef;
use engine::offline::{RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineHandle};
use project::ids::{
    ClipId, MAX_INSERTS, NoteId, PatchId, PatternId, ReturnId, SYNTH_SUB, Slot, strip,
};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, Note, PanLaw, Pattern, Project, ReturnModel,
    SendModel, StripModel, Tap,
};

/// The note that plays a sound.
#[derive(Debug, Clone, Copy)]
struct Key(u8);

/// Where a channel strip sits on its track.
#[derive(Debug, Clone, Copy)]
struct Sub(u8);

const KICK: Key = Key(60);
const SNARE: Key = Key(62);
const HAT_A: Key = Key(64);
const HAT_B: Key = Key(65);
const CRASH: Key = Key(67);
/// Factory preset used by the synth tests.
const SYNTH: PatchId = PatchId(1);
const BLOCKS: usize = 200;

fn kit() -> Project {
    hold_crash_bank();
    let mut p = drum_project(kit_drums());
    // Room under the limiter, so that signals add up linearly.
    p.tracks[0].strip.fader_db = -12.0;
    p
}

fn synth() -> Project {
    let mut p = drum_project(InstrumentRef::Synth(SYNTH));
    p.tracks[0].strip.fader_db = -12.0;
    p
}

/// The patch the pad on `note` plays.
fn pad_patch(p: &Project, Key(note): Key) -> PatchId {
    let pad = p.drum_kits[0].pads.iter().find(|pad| pad.note == note);
    pad.expect("a test pad").patch()
}

fn insert(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }
}

fn drive() -> StripModel {
    StripModel {
        inserts: vec![insert(EffectKind::Drive, &[("drive_db", 18.0)])],
        ..StripModel::default()
    }
}

fn sending(tap: Tap) -> StripModel {
    StripModel {
        sends: vec![SendModel {
            to: ReturnId(7),
            level_db: 0.0,
            pre_fader: tap == Tap::PreFader,
        }],
        ..StripModel::default()
    }
}

/// `p` with an empty return, whose meter shows what the sends carried.
fn with_return(mut p: Project) -> Project {
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(7),
        slot: Slot(0),
        ..ReturnModel::default()
    });
    p
}

/// A live engine set up from `p` as a resync does it.
fn engine(p: &Project) -> (Engine, EngineHandle) {
    let (e, mut h) = bare();
    send_batch(&mut h, engine::build::mixer_commands(p, common::SR));
    (e, h)
}

fn note_on(Key(pitch): Key) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 100,
    }
}

/// `p` playing `notes` from frame 0, after `extra` commands.
fn play(p: &Project, extra: Vec<Command>, notes: &[Key]) -> Vec<f32> {
    let (mut e, mut h) = engine(p);
    send_batch(&mut h, extra);
    send_batch(&mut h, notes.iter().map(|&n| note_on(n)).collect());
    render_blocks(&mut e, BLOCKS)
}

/// The peak of return 0 while `p` plays `notes`.
fn return_peak(p: &Project, notes: &[Key]) -> (f32, f32) {
    let (mut e, mut h) = engine(p);
    send_batch(&mut h, notes.iter().map(|&n| note_on(n)).collect());
    render_blocks(&mut e, BLOCKS);
    let m = h.shared.meters.return_(0).take();
    (m.peak_l, m.peak_r)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0, |m, (x, y)| m.max((x - y).abs()))
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

/// `AddStrip` of a neutral channel on each of `subs`, which the model never
/// stores but the engine gets for a new channel.
fn neutral_subs(subs: &[Sub]) -> Vec<Command> {
    let channels: Vec<_> = subs.iter().map(|s| (s.0, StripModel::default())).collect();
    engine::build::channel_commands(Slot(0), &channels, &[], common::SR)
}

fn assert_identity(p: &Project, subs: &[Sub], notes: &[Key]) {
    let plain = play(p, Vec::new(), notes);
    let through = play(p, neutral_subs(subs), notes);
    assert!(peak(&plain) > 0.01, "the test makes sound");
    assert_eq!(bits(&plain), bits(&through));
}

#[test]
fn a_neutral_channel_is_a_bit_exact_identity() {
    for law in [PanLaw::Zero, PanLaw::Minus3dB] {
        let mut p = synth();
        p.mixer.pan_law = law;
        p.tracks[0].strip.pan = 0.3;
        p.tracks[0].strip.inserts = vec![insert(EffectKind::Eq, &[("b3_gain_db", 4.0)])];
        // The pan law is applied once: by the track strip.
        assert_identity(&p, &[Sub(SYNTH_SUB)], &[Key(48), Key(55)]);
        let mut p = kit();
        p.mixer.pan_law = law;
        assert_identity(&p, &[Sub(0)], &[KICK]);
        assert_identity(&p, &[Sub(4)], &[CRASH]);
    }
}

#[test]
fn neutral_channels_on_every_pad_keep_the_kit_within_rounding() {
    let p = kit();
    let notes = [KICK, SNARE, HAT_B, CRASH];
    let plain = play(&p, Vec::new(), &notes);
    let through = play(&p, neutral_subs(&[0, 1, 2, 3, 4].map(Sub)), &notes);
    let diff = max_diff(&plain, &through);
    assert!(diff < 1e-6, "{diff}");
}

#[test]
fn a_pad_effect_leaves_the_other_pads_alone() {
    let plain = kit();
    let mut p = kit();
    p.channels.insert(pad_patch(&p, SNARE), drive());
    let notes = |p: &Project, n: &[Key]| play(p, Vec::new(), n);
    let kick_diff = max_diff(&notes(&p, &[KICK]), &notes(&plain, &[KICK]));
    assert!(kick_diff < 1e-6, "{kick_diff}");
    let (snare, plain_snare) = (notes(&p, &[SNARE]), notes(&plain, &[SNARE]));
    assert!(max_diff(&snare, &plain_snare) > 0.01, "the effect is heard");
    let both = notes(&p, &[KICK, SNARE]);
    let plain_both = notes(&plain, &[KICK, SNARE]);
    let added: Vec<f32> = both.iter().zip(&plain_both).map(|(a, b)| a - b).collect();
    let alone: Vec<f32> = snare.iter().zip(&plain_snare).map(|(a, b)| a - b).collect();
    let diff = max_diff(&added, &alone);
    assert!(diff < 1e-5, "{diff}");
}

/// A kit whose snare sends to the return, with `change` made to the project.
fn snare_send(tap: Tap, change: impl FnOnce(&mut Project)) -> (f32, f32) {
    let mut p = with_return(kit());
    p.tracks[0].strip.fader_db = 0.0;
    p.channels.insert(pad_patch(&p, SNARE), sending(tap));
    change(&mut p);
    return_peak(&p, &[SNARE])
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() <= 1e-4 * b.abs().max(1.0), "{a} vs {b}");
}

#[test]
fn pad_sends_follow_the_track() {
    let other_solo = |p: &mut Project| {
        let mut other = p.tracks[0].clone();
        other.id = project::ids::TrackId(202);
        other.slot = Slot(1);
        other.instrument = InstrumentRef::Synth(SYNTH);
        other.strip.solo = true;
        p.tracks.push(other);
    };
    for tap in [Tap::PreFader, Tap::PostFader] {
        let base = snare_send(tap, |_| {});
        assert!(base.0 > 0.001, "{base:?}");
        let muted = snare_send(tap, |p| p.tracks[0].strip.mute = true);
        assert_eq!(muted, (0.0, 0.0), "muted track, {tap:?}");
        assert_eq!(
            snare_send(tap, other_solo),
            (0.0, 0.0),
            "soloed away, {tap:?}"
        );
        let trimmed = snare_send(tap, |p| p.tracks[0].strip.trim_db = -6.0);
        close(trimmed.0, base.0 * 10.0f32.powf(-0.3));
        // The track's inserts do not reach the pad's sends.
        let inserted = snare_send(tap, |p| p.tracks[0].strip.inserts = drive().inserts);
        assert_eq!(inserted, base, "{tap:?}");
    }
    let (pre, post) = (
        snare_send(Tap::PreFader, |_| {}),
        snare_send(Tap::PostFader, |_| {}),
    );
    let faded = |p: &mut Project| p.tracks[0].strip.fader_db = -6.0;
    assert_eq!(
        snare_send(Tap::PreFader, faded),
        pre,
        "a pre send ignores the fader"
    );
    close(
        snare_send(Tap::PostFader, faded).0,
        post.0 * 10.0f32.powf(-0.3),
    );
    let panned = |p: &mut Project| p.tracks[0].strip.pan = -1.0;
    assert_eq!(
        snare_send(Tap::PreFader, panned),
        pre,
        "a pre send ignores the pan"
    );
    let (l, r) = snare_send(Tap::PostFader, panned);
    assert!(l > 0.001 && r == 0.0, "{l} {r}");
}

#[test]
fn a_pads_own_mute_and_level_shape_it_and_its_sends() {
    for tap in [Tap::PreFader, Tap::PostFader] {
        let muted = snare_send(tap, |p| {
            let patch = pad_patch(p, SNARE);
            p.channels.get_mut(&patch).unwrap().mute = true;
        });
        assert_eq!(muted, (0.0, 0.0), "{tap:?}");
    }
    let plain = kit();
    let mut p = kit();
    let level = StripModel {
        fader_db: -6.0,
        ..StripModel::default()
    };
    p.channels.insert(pad_patch(&p, SNARE), level);
    let (quiet, loud) = (
        play(&p, Vec::new(), &[SNARE]),
        play(&plain, Vec::new(), &[SNARE]),
    );
    close(peak(&quiet), peak(&loud) * 10.0f32.powf(-0.3));
}

#[test]
fn a_soloed_kit_with_a_pad_channel_is_heard_at_full_level_at_once() {
    let mut p = kit();
    p.channels.insert(pad_patch(&p, SNARE), drive());
    let unsoloed = play(&p, Vec::new(), &[SNARE]);
    p.tracks[0].strip.solo = true;
    let soloed = play(&p, Vec::new(), &[SNARE]);
    assert_eq!(bits(&soloed), bits(&unsoloed));
    // A channel installed while its track is already soloed starts settled.
    let mut without = kit();
    without.tracks[0].strip.solo = true;
    let added = engine::build::channel_commands(Slot(0), &[(1, drive())], &[], common::SR);
    let late = play(&without, added, &[SNARE]);
    assert_eq!(bits(&late), bits(&soloed));
}

#[test]
fn a_key_only_tracks_channels_are_silent_on_the_master_but_still_send() {
    let mut p = with_return(kit());
    p.channels
        .insert(pad_patch(&p, SNARE), sending(Tap::PostFader));
    let (mut e, mut h) = engine(&p);
    send_batch(&mut h, vec![routing_with_key_only(&[0]), note_on(SNARE)]);
    let out = render_blocks(&mut e, BLOCKS);
    assert!(h.shared.meters.return_(0).take().peak_l > 0.001);
    // The master holds the (dry) return only.
    let dry = play(&kit(), Vec::new(), &[SNARE]);
    assert!(peak(&out) > 0.0);
    assert!(max_diff(&out, &dry) > 0.001);
    // Without the send, nothing of the channel is left to hear.
    let mut unsent = kit();
    unsent.channels.insert(pad_patch(&unsent, SNARE), drive());
    let silent = play(&unsent, vec![routing_with_key_only(&[0])], &[SNARE]);
    assert_eq!(peak(&silent), 0.0);
}

#[test]
fn a_choke_cuts_the_voices_and_leaves_the_channels_tail() {
    let p = kit();
    let mut echoing = kit();
    let delay = insert(
        EffectKind::Delay,
        &[("time_ms", 300.0), ("feedback", 0.0), ("mix", 0.5)],
    );
    echoing.channels.insert(
        pad_patch(&echoing, HAT_B),
        StripModel {
            inserts: vec![delay],
            ..StripModel::default()
        },
    );
    let choked = |p: &Project| {
        let (mut e, mut h) = engine(p);
        send_batch(&mut h, vec![note_on(HAT_B)]);
        let mut out = render_blocks(&mut e, 8);
        send_batch(&mut h, vec![note_on(HAT_A)]);
        out.extend(render_blocks(&mut e, 300));
        // 300..350 ms, in interleaved samples.
        out[28_800..33_600].to_vec()
    };
    let (dry, wet) = (choked(&p), choked(&echoing));
    assert!(
        peak(&wet) > 10.0 * peak(&dry) + 1e-4,
        "{} {}",
        peak(&wet),
        peak(&dry)
    );
}

#[test]
fn a_synth_channel_processes_the_synth_before_its_track() {
    let plain = play(&synth(), Vec::new(), &[Key(48)]);
    let mut p = synth();
    p.channels.insert(SYNTH, drive());
    let driven = play(&p, Vec::new(), &[Key(48)]);
    assert!(max_diff(&plain, &driven) > 0.01);
}

#[test]
fn a_patch_shared_by_two_pads_gives_each_its_own_strip() {
    let mut p = kit();
    let patch = pad_patch(&p, SNARE);
    p.drum_kits[0].pads[0].source = project::model::PadSource::Patch(patch);
    p.channels.insert(patch, drive());
    let (mut e, _h) = engine(&p);
    render_blocks(&mut e, 1);
    let subs: Vec<_> = e
        .mixer_state()
        .subs
        .iter()
        .map(|s| (s.track, s.sub))
        .collect();
    assert_eq!(subs, [(0, 0), (0, 1)]);
}

fn state_subs(e: &mut Engine, h: &mut EngineHandle, cmds: Vec<Command>) -> Vec<(u8, u8)> {
    send_batch(h, cmds);
    render_blocks(e, 1);
    h.collect_garbage();
    e.mixer_state()
        .subs
        .iter()
        .map(|s| (s.track, s.sub))
        .collect()
}

#[test]
fn channels_go_with_their_instrument_and_their_track() {
    let mut p = kit();
    p.channels.insert(pad_patch(&p, SNARE), drive());
    let (mut e, mut h) = engine(&p);
    assert_eq!(state_subs(&mut e, &mut h, Vec::new()), [(0, 1)]);
    let sub = StripRef::Sub { track: 0, sub: 1 };
    assert_eq!(
        state_subs(&mut e, &mut h, vec![Command::RemoveStrip(sub)]),
        []
    );
    let resync = engine::build::resync_commands(&p.mixer_snapshot(), common::SR);
    assert_eq!(state_subs(&mut e, &mut h, resync), [(0, 1)]);
    let swap = vec![common::rig::kit_cmd()];
    assert_eq!(state_subs(&mut e, &mut h, swap), []);
    let again = engine::build::resync_commands(&p.mixer_snapshot(), common::SR);
    assert_eq!(state_subs(&mut e, &mut h, again), [(0, 1)]);
    let gone = vec![Command::RemoveStrip(StripRef::Track(0))];
    assert_eq!(state_subs(&mut e, &mut h, gone), []);
    assert_eq!(h.shared.leaked_garbage(), 0);
}

#[test]
fn commands_for_a_channel_that_is_not_there_are_ignored() {
    let (mut e, mut h) = engine(&kit());
    let nowhere = [
        StripRef::Sub { track: 0, sub: 3 },
        StripRef::Sub { track: 0, sub: 31 },
        StripRef::Sub { track: 200, sub: 0 },
    ];
    let mut cmds = Vec::new();
    for strip in nowhere {
        cmds.push(Command::RemoveStrip(strip));
        cmds.push(Command::SetMute { strip, on: true });
        cmds.push(Command::InsertEffect(engine::build::insert_swap(
            common::SR,
            strip,
            0,
            &InsertModel::default(),
        )));
    }
    // And one past the last sub as a new strip.
    let out_of_range = (31, StripModel::default());
    cmds.extend(engine::build::channel_commands(
        Slot(0),
        &[out_of_range],
        &[],
        common::SR,
    ));
    assert_eq!(state_subs(&mut e, &mut h, cmds), []);
}

#[test]
fn channel_parameters_reach_the_channel_by_id() {
    let mut p = kit();
    p.channels.insert(pad_patch(&p, SNARE), drive());
    let (mut e, mut h) = engine(&p);
    let fader = project::ids::ParamId::track_strip(0, strip::FADER_DB).for_sub(1);
    let index = engine::effects::param_descs(EffectKind::Drive)
        .iter()
        .position(|d| d.key == "drive_db")
        .expect("Drive has a drive") as u16;
    let drive_db = project::ids::ParamId::track_insert(0, 0, index).for_sub(1);
    let bypass = project::ids::ParamId::track_insert(0, 0, project::ids::insert::BYPASS).for_sub(1);
    let set = |id, value| Command::SetParam { id, value };
    send_batch(
        &mut h,
        vec![set(fader, -9.0), set(drive_db, 6.0), set(bypass, 1.0)],
    );
    render_blocks(&mut e, 1);
    let state = e.mixer_state();
    let sub = &state.subs[0].strip;
    assert_eq!((sub.fader_db, sub.inserts[0].bypass), (-9.0, true));
    assert_eq!(sub.inserts[0].params[usize::from(index)], (index, 6.0));
    assert_eq!(state.tracks[0].as_ref().unwrap().fader_db, -12.0);
}

#[test]
fn every_parameter_index_fits_below_the_sub_bits() {
    let strip_params = [
        strip::FADER_DB,
        strip::TRIM_DB,
        strip::PAN,
        strip::SEND_LEVEL_DB_BASE + 7,
        strip::SEND_PRE_BASE + 7,
        strip::LIMITER_RELEASE_MS,
    ];
    let effects = [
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
    ];
    let most = effects
        .iter()
        .map(|&k| engine::effects::param_descs(k).len())
        .max();
    assert!(strip_params.iter().all(|&p| p < 1024));
    assert!(most.unwrap() < 1024);
    for sub in 0..=SYNTH_SUB {
        let insert = MAX_INSERTS as u8 - 1;
        let id = project::ids::ParamId::track_insert(63, insert, 0x3FF).for_sub(sub);
        assert_eq!(id.kind(), Some(project::ids::ParamKind::SubStrip));
        let got = (id.slot(), id.insert(), id.sub(), id.without_sub().param());
        assert_eq!(got, (63, insert, sub, 0x3FF));
    }
}

/// One bar of kick and snare on the kit track.
fn song(mut p: Project) -> Project {
    let notes = [(0, KICK), (960, SNARE), (1920, KICK), (2880, SNARE)]
        .iter()
        .enumerate()
        .map(|(i, &(start, Key(pitch)))| Note {
            id: NoteId(i as u64 + 1),
            start,
            length: 240,
            pitch,
            velocity: 100,
        })
        .collect();
    p.patterns.push(Pattern {
        id: PatternId(1),
        length: 3840,
        notes,
        ..Pattern::default()
    });
    p.tracks[0].clips.push(Clip {
        id: ClipId(1),
        pattern: PatternId(1),
        length: 3840,
        ..Clip::default()
    });
    p
}

fn export(p: &Project) -> Vec<f32> {
    let mut sink = VecSink::default();
    let stats = render_project(p, &RenderOptions::default(), &mut sink, None).unwrap();
    assert_eq!(stats.non_finite_samples, 0);
    sink.samples
}

#[test]
fn an_exported_song_includes_its_channels() {
    let plain = export(&song(kit()));
    let mut p = song(kit());
    p.channels.insert(pad_patch(&p, SNARE), drive());
    let driven = export(&p);
    let frames = plain.len().min(driven.len());
    assert!(max_diff(&plain[..frames], &driven[..frames]) > 0.01);
    assert!(max_step(&driven) < 1.0);
}
