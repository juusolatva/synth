//! Key-only tracks, key taps and processing order (PLAN.md 5.3).

mod common;

use common::mixer_util::*;
use common::rig::*;
use engine::mixer::{StripInit, StripRef};
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, EngineHandle};

/// Key source: track 0, DC 0.2, key-only, fader -6 dB. Destination: track 1
/// (silent instrument) with a `KeyedAdd` insert, output master. Returns the
/// master peak and the source's meter peak after settling.
fn keyed_peaks(tap: project::model::Tap, extra: Vec<Command>) -> (f32, f32) {
    let (mut e, mut h) = bare();
    let source = StripInit {
        fader_db: -6.0,
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &source),
            dc_cmd(0, 0.2),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, 0.0),
            keyed_insert(StripRef::Track(1), 0),
        ],
    );
    let mut table = key_table(0, tap, 1, &[0, 1]);
    table.outputs[0] = project::model::Output::None;
    send_batch(&mut h, vec![Command::SetRouting(table)]);
    send(&mut h, extra);
    let master = measure(&mut e, &h).peak_l;
    h.shared.meters.track(0).take();
    render_blocks(&mut e, 4);
    (master, h.shared.meters.track(0).take().peak_l)
}

#[test]
fn key_only_track_is_processed_tapped_and_not_heard() {
    use project::model::Tap::{PostFader, PreFader};
    let post = dsp::db::db_to_gain(-6.0) * 0.2;
    let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} vs {b}");
    // Pre tap ignores the fader; the key-only strip's own meter is post fader.
    let (master, meter) = keyed_peaks(PreFader, vec![]);
    close(master, 0.2);
    close(meter, post);
    // The post tap follows the fader.
    close(keyed_peaks(PostFader, vec![]).0, post);
    // Mute never touches the taps; the key-only strip itself is silent then.
    let muted = keyed_peaks(PreFader, vec![mute(Slot(0))]);
    close(muted.0, 0.2);
    close(muted.1, 0.0);
    close(keyed_peaks(PostFader, vec![mute(Slot(0))]).0, post);
    // A source that solo hides is still a key (the destination is soloed).
    close(keyed_peaks(PreFader, vec![solo(Slot(1))]).0, 0.2);
}

#[test]
fn a_missing_or_removed_source_gives_a_silent_key() {
    use project::model::Tap::PreFader;
    let (mut e, mut h) = bare();
    let mut table = key_table(5, PreFader, 1, &[5, 1]);
    table.outputs[5] = project::model::Output::None;
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, 0.0),
            keyed_insert(StripRef::Track(1), 0),
            Command::SetRouting(table),
        ],
    );
    assert_eq!(measure(&mut e, &h).peak_l, 0.0, "slot 5 has no strip");
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(5), &neutral()), dc_cmd(5, 0.3)],
    );
    assert!((measure(&mut e, &h).peak_l - 0.3).abs() < 1e-4);
    send(&mut h, vec![Command::RemoveStrip(StripRef::Track(5))]);
    assert_eq!(
        measure(&mut e, &h).peak_l,
        0.0,
        "the removed source is silent"
    );
}

/// Source in slot 40 (DC 0.3), destination in slot 3 keyed from its pre tap.
fn order_rig(order: &[u8]) -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(40), &neutral()),
            dc_cmd(40, 0.3),
            strip_cmd(StripRef::Track(3), &neutral()),
            dc_cmd(3, 0.0),
            keyed_insert(StripRef::Track(3), 0),
            Command::SetRouting(key_table(40, project::model::Tap::PreFader, 3, order)),
        ],
    );
    (e, h)
}

#[test]
fn processing_order_follows_the_table() {
    let (mut e, h) = order_rig(&[40, 3]);
    render_blocks(&mut e, 1);
    let peak = h.shared.meters.track(3).take().peak_l;
    assert!((peak - 0.3).abs() < 1e-6, "the key is this block's: {peak}");
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "read before it was written")]
fn a_destination_before_its_source_trips_the_debug_stamp() {
    let (mut e, _h) = order_rig(&[]); // ascending slots: 3 runs before 40
    render_blocks(&mut e, 1);
}

#[test]
fn two_valid_orders_match_within_1e_6() {
    let run = |order: &[u8]| {
        let (mut e, mut h) = bare();
        let init = with_send(SendSpec {
            slot: 0,
            level_db: -6.0,
            pre: false,
        });
        let mut cmds = vec![strip_cmd(StripRef::Return(0), &neutral())];
        for t in 0..3u8 {
            cmds.push(strip_cmd(StripRef::Track(t), &init));
            cmds.push(instrument_cmd(
                t,
                SynthInstrument::new(SRF, SynthPatch::default()),
            ));
        }
        let mut table = Box::<project::routing::RoutingTable>::default();
        table.order[..order.len()].copy_from_slice(order);
        table.order_len = order.len() as u8;
        cmds.push(Command::SetRouting(table));
        for (t, pitch) in [(0u8, 52u8), (1, 59), (2, 66)] {
            cmds.push(Command::NoteOn {
                track: t,
                pitch,
                vel: 100,
            });
        }
        send_batch(&mut h, cmds);
        render_blocks(&mut e, 300)
    };
    let (a, b) = (run(&[0, 1, 2]), run(&[2, 0, 1]));
    assert!(a.iter().any(|&x| x.abs() > 0.01));
    let worst = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-6, "worst difference {worst}");
}
