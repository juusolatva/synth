//! Bar, beat and snap helpers (`project::timing`).

use proptest::prelude::*;

use project::timing::{
    BarPos, PPQ, bar_len_ticks, bar_pos, beat_len_ticks, snap_floor, snap_nearest, tick_of_bar,
};

const SIGNATURES: [(u8, u8); 4] = [(4, 4), (3, 4), (6, 8), (7, 8)];

/// Every (bar, beat, tick-in-beat) probe of `ts`: bars 0, 1, 5, 99, each beat, three ticks.
fn probes(ts: (u8, u8)) -> Vec<(i64, i64, i64)> {
    let beat_len = beat_len_ticks(ts);
    let beats = bar_len_ticks(ts) / beat_len;
    let ticks = [0, 1, beat_len - 1];
    [0, 1, 5, 99]
        .into_iter()
        .flat_map(|bar0| (0..beats).map(move |beat0| (bar0, beat0)))
        .flat_map(|(bar0, beat0)| ticks.map(|t| (bar0, beat0, t)))
        .collect()
}

#[test]
fn bar_pos_round_trips_in_all_signatures() {
    for ts in SIGNATURES {
        for (bar0, beat0, tick_in_beat) in probes(ts) {
            let tick = tick_of_bar(bar0, ts) + beat0 * beat_len_ticks(ts) + tick_in_beat;
            let expected = BarPos {
                bar: bar0 + 1,
                beat: u32::try_from(beat0 + 1).unwrap(),
                tick_in_beat: u32::try_from(tick_in_beat).unwrap(),
            };
            assert_eq!(bar_pos(tick, ts), expected, "{ts:?} tick {tick}");
        }
    }
    assert_eq!(bar_len_ticks((4, 4)), 4 * PPQ);
    assert_eq!(bar_len_ticks((3, 4)), 3 * PPQ);
    assert_eq!(bar_len_ticks((6, 8)), 6 * PPQ / 2);
    assert_eq!(bar_len_ticks((7, 8)), 7 * PPQ / 2);
    assert_eq!(beat_len_ticks((6, 8)), PPQ / 2);
}

#[test]
fn bar_pos_negative_ticks() {
    let ts = (4, 4);
    assert_eq!(
        bar_pos(-1, ts),
        BarPos {
            bar: 0,
            beat: 4,
            tick_in_beat: 959
        }
    );
    assert_eq!(bar_pos(-4 * PPQ, ts).bar, 0);
    assert_eq!(bar_pos(-4 * PPQ - 1, ts).bar, -1);
    assert_eq!(tick_of_bar(-1, ts), -4 * PPQ);
    assert_eq!(bar_pos(tick_of_bar(-3, (7, 8)), (7, 8)).bar, -2);
}

#[test]
fn zero_signature_parts_never_give_a_zero_grid() {
    for ts in [(0, 4), (4, 0), (0, 0)] {
        assert!(bar_len_ticks(ts) >= 1);
        assert!(beat_len_ticks(ts) >= 1);
        let _ = bar_pos(12_345, ts);
    }
}

proptest! {
    #[test]
    fn snap_floor_is_idempotent_and_not_after_tick(
        tick in -1_000_000_000i64..1_000_000_000,
        grid in 1i64..20_000,
    ) {
        let f = snap_floor(tick, grid);
        prop_assert!(f <= tick);
        prop_assert!(tick - f < grid);
        prop_assert_eq!(f % grid, 0);
        prop_assert_eq!(snap_floor(f, grid), f);
    }

    #[test]
    fn snap_nearest_is_within_half_grid(
        tick in -1_000_000_000i64..1_000_000_000,
        grid in 1i64..20_000,
    ) {
        let n = snap_nearest(tick, grid);
        prop_assert_eq!(n % grid, 0);
        prop_assert!((n - tick).abs() * 2 <= grid);
        prop_assert_eq!(snap_nearest(n, grid), n);
    }
}

#[test]
fn snap_handles_exact_halves_and_degenerate_grids() {
    assert_eq!(snap_nearest(120, 240), 240, "a tie rounds up");
    assert_eq!(snap_nearest(-120, 240), 0);
    assert_eq!(snap_nearest(119, 240), 0);
    assert_eq!(snap_floor(-1, 240), -240);
    assert_eq!(snap_floor(500, 0), 500, "grid 0 counts as 1");
}
