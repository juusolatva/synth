//! Where the tail of an export ends: after enough quiet, or faded out at its
//! maximum.

use project::automation::{AutoLane, BYPASS_KEY};
use project::model::{EffectKind, InsertModel, Project};
use project::note_len::NOTE_LENGTHS;
use project::timing::PPQ;

use crate::effects::param_descs;

/// A tail ends when the output stays below this (-80 dBFS) ...
const TAIL_SILENCE_PEAK: f32 = 1e-4;

/// ... for this many seconds, or for longer than the gaps that the project's
/// delays and tremolos leave.
const TAIL_SILENCE_S: f32 = 0.5;

/// The quiet needed is this many times the longest gap, if that is more.
const TAIL_GAP_MARGIN: f64 = 1.1;

/// A tail that reaches its maximum is faded out over this many seconds.
const TAIL_FADE_S: f64 = 0.05;

/// A tremolo at least this deep can hold a tail below the silence threshold
/// for part of its cycle (its trough is 20 dB down or more).
const DEEP_TREMOLO: f32 = 0.9;

/// Every insert of every strip that sounds at some time.
fn sounding_inserts(project: &Project) -> impl Iterator<Item = &InsertModel> {
    let strips = project.tracks.iter().map(|t| &t.strip);
    let returns = project.mixer.returns.iter().map(|r| &r.strip);
    strips
        .chain(returns)
        .chain(project.channels.values())
        .flat_map(|strip| &strip.inserts)
        .chain(&project.mixer.master.inserts)
        .filter(|insert| sounds(insert))
}

/// The longest time of a delay that sounds, on any strip, in seconds (0 without
/// one), with what automation lanes make of it.
pub(super) fn longest_delay_s(project: &Project) -> f64 {
    sounding_inserts(project)
        .filter_map(delay_s)
        .fold(0.0, f64::max)
}

/// The longest cycle of a tremolo that sounds and can near silence its strip,
/// in seconds (0 without one), with what automation lanes make of it.
pub(super) fn longest_tremolo_s(project: &Project) -> f64 {
    // A synced cycle is longest at the slowest tempo of the song.
    let tempo = project.timing.tempo.iter().map(|p| p.bpm);
    let slowest = tempo.reduce(f32::min).unwrap_or(120.0);
    sounding_inserts(project)
        .filter_map(|insert| tremolo_s(insert, slowest))
        .fold(0.0, f64::max)
}

/// The least and the most that `key` of `insert` is set to: by its lane in
/// place of the knob, if it has one. `None` for an unknown key.
fn range(insert: &InsertModel, key: &str) -> Option<(f32, f32)> {
    let desc = param_descs(insert.kind).iter().find(|d| d.key == key)?;
    let (low, high) = match lane(insert, key) {
        Some(lane) => lane
            .points
            .iter()
            .map(|p| p.value)
            .fold((desc.max, desc.min), |(low, high), v| {
                (low.min(v), high.max(v))
            }),
        None => {
            let knob = insert.params.get(key).copied().unwrap_or(desc.default);
            (knob, knob)
        }
    };
    Some((desc.clamp(low), desc.clamp(high)))
}

/// The longest cycle of `insert`, if it is a tremolo that is ever deep enough
/// and not a pan. `bpm` is the tempo of a synced cycle.
fn tremolo_s(insert: &InsertModel, bpm: f32) -> Option<f64> {
    if insert.kind != EffectKind::Tremolo {
        return None;
    }
    let (depth, mode) = (range(insert, "depth")?.1, range(insert, "mode")?.0);
    if depth < DEEP_TREMOLO || mode >= 0.5 {
        return None;
    }
    let (shortest, longest) = range(insert, "sync")?;
    // A lower index is a longer note.
    let synced = (longest >= 1.0).then(|| {
        let ticks = NOTE_LENGTHS[(shortest.max(1.0) as usize - 1).min(NOTE_LENGTHS.len() - 1)].1;
        ticks as f64 / PPQ as f64 * 60.0 / f64::from(bpm)
    });
    let rate_hz = range(insert, "rate_hz")?.0;
    let free = (shortest < 1.0).then(|| 1.0 / f64::from(rate_hz));
    synced.into_iter().chain(free).reduce(f64::max)
}

/// The lane of `key` of `insert` that is followed.
fn lane<'a>(insert: &'a InsertModel, key: &str) -> Option<&'a AutoLane> {
    insert.automation.get(key).filter(|lane| !lane.muted)
}

/// Whether `insert` sounds at some time: its bypass lane says so in place of
/// the knob.
fn sounds(insert: &InsertModel) -> bool {
    match lane(insert, BYPASS_KEY) {
        Some(lane) => lane.points.iter().any(|p| p.value == 0.0),
        None => !insert.bypass,
    }
}

/// The longest delay time of `insert`, if it is a delay.
fn delay_s(insert: &InsertModel) -> Option<f64> {
    if insert.kind != EffectKind::Delay {
        return None;
    }
    Some(f64::from(range(insert, "time_ms")?.1) / 1000.0)
}

/// Tracks the tail: where it starts, how long it is and how long the output
/// has been quiet.
#[derive(Debug)]
pub(super) struct Tail {
    quiet_frames: u64,
    quiet_needed: u64,
    pub(super) max_frames: u64,
    pub(super) frames: u64,
    /// Length of the fade before `max_frames`.
    fade_frames: u64,
}

impl Tail {
    pub(super) fn new(sample_rate: u32, max_tail_s: f32) -> Self {
        let rate = f64::from(sample_rate);
        // A NaN or negative length means no tail.
        let max_frames = (rate * f64::from(max_tail_s.max(0.0))) as u64;
        Self {
            quiet_frames: 0,
            quiet_needed: (rate * f64::from(TAIL_SILENCE_S)).ceil() as u64,
            max_frames,
            frames: 0,
            fade_frames: ((rate * TAIL_FADE_S) as u64).min(max_frames),
        }
    }

    /// Waits for more quiet than a gap of `gap_s` in a tail that goes on:
    /// that between the echoes of a delay, or the quiet part of a tremolo's
    /// cycle, or both one after the other.
    pub(super) fn outlast_gaps(mut self, sample_rate: u32, gap_s: f64) -> Self {
        let frames = (f64::from(sample_rate) * gap_s * TAIL_GAP_MARGIN).ceil() as u64;
        self.quiet_needed = self.quiet_needed.max(frames);
        self
    }

    pub(super) fn is_over(&self) -> bool {
        self.frames >= self.max_frames || self.quiet_frames >= self.quiet_needed
    }

    /// Whether the maximum ended the tail while it still had to be listened to.
    pub(super) fn is_capped(&self) -> bool {
        self.max_frames > 0
            && self.frames >= self.max_frames
            && self.quiet_frames < self.quiet_needed
    }

    /// The gain of the next frame: below 1 only in the fade before the
    /// maximum, and 0 on its last frame.
    fn fade(&self) -> f32 {
        let left = self.max_frames.saturating_sub(self.frames);
        if left > self.fade_frames {
            1.0
        } else {
            (left.saturating_sub(1) as f64 / self.fade_frames as f64) as f32
        }
    }

    /// Takes the next frame of the tail, as rendered, and fades it.
    pub(super) fn take(&mut self, frame: &mut [f32; 2]) {
        let gain = self.fade();
        self.accept(*frame);
        if gain < 1.0 {
            *frame = frame.map(|x| x * gain);
        }
    }

    fn accept(&mut self, frame: [f32; 2]) {
        self.frames += 1;
        if frame[0].abs() < TAIL_SILENCE_PEAK && frame[1].abs() < TAIL_SILENCE_PEAK {
            self.quiet_frames += 1;
        } else {
            self.quiet_frames = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_threshold_is_minus_80_dbfs_on_either_channel() {
        let mut t = Tail::new(48_000, 10.0);
        assert_eq!(t.quiet_needed, 24_000);
        t.accept([5e-5, 5e-5]);
        t.accept([5e-5, -5e-5]);
        assert_eq!(t.quiet_frames, 2, "half the threshold is quiet");
        t.accept([2e-4, 0.0]);
        assert_eq!(t.quiet_frames, 0, "a loud left channel resets");
        t.accept([5e-5, 5e-5]);
        t.accept([0.0, 2e-4]);
        assert_eq!(t.quiet_frames, 0, "a loud right channel resets");
        t.accept([5e-5, 5e-5]);
        t.accept([TAIL_SILENCE_PEAK, 0.0]);
        assert_eq!(t.quiet_frames, 0, "exactly the threshold is loud");
        assert_eq!(t.frames, 7);
        assert!(!t.is_over());
    }

    #[test]
    fn the_tail_ends_after_enough_quiet_or_at_the_cap() {
        let mut t = Tail::new(1000, 10.0);
        for _ in 0..499 {
            t.accept([0.0, 0.0]);
        }
        assert!(!t.is_over());
        t.accept([0.0, 0.0]);
        assert!(t.is_over(), "0.5 s of quiet");
        let mut t = Tail::new(1000, 0.05);
        for _ in 0..49 {
            t.accept([1.0, 1.0]);
        }
        assert!(!t.is_over());
        t.accept([1.0, 1.0]);
        assert!(t.is_over(), "the cap");
    }

    #[test]
    fn a_delay_longer_than_the_quiet_window_widens_it() {
        let needed = |delay_s| {
            Tail::new(1000, 10.0)
                .outlast_gaps(1000, delay_s)
                .quiet_needed
        };
        assert_eq!(needed(0.0), 500);
        assert_eq!(needed(0.4), 500, "a short delay changes nothing");
        assert_eq!(needed(2.0), 2200);
    }

    #[test]
    fn the_longest_delay_of_any_strip_counts_unless_bypassed() {
        use project::model::{ReturnModel, StripModel};
        let delay = |ms: f32| InsertModel {
            kind: EffectKind::Delay,
            params: [("time_ms".to_owned(), ms)].into(),
            ..InsertModel::default()
        };
        let strip = |insert| StripModel {
            inserts: vec![insert],
            ..StripModel::default()
        };
        let mut p = Project::default();
        assert_eq!(longest_delay_s(&p), 0.0);
        p.tracks.push(project::model::Track {
            strip: strip(delay(700.0)),
            ..Default::default()
        });
        assert!((longest_delay_s(&p) - 0.7).abs() < 1e-6);
        p.mixer.returns.push(ReturnModel {
            strip: strip(delay(900.0)),
            ..ReturnModel::default()
        });
        assert!((longest_delay_s(&p) - 0.9).abs() < 1e-6);
        p.channels
            .insert(project::ids::PatchId(1), strip(delay(1100.0)));
        assert!((longest_delay_s(&p) - 1.1).abs() < 1e-6);
        p.mixer.master.inserts.push(delay(9000.0));
        assert!((longest_delay_s(&p) - 4.0).abs() < 1e-6, "clamped");
        p.mixer.master.inserts[0].bypass = true;
        assert!((longest_delay_s(&p) - 1.1).abs() < 1e-6);
        p.mixer.master.inserts[0] = InsertModel {
            kind: EffectKind::Delay,
            ..InsertModel::default()
        };
        p.channels.clear();
        p.mixer.returns.clear();
        p.tracks.clear();
        assert!((longest_delay_s(&p) - 0.25).abs() < 1e-6, "the default");
    }

    #[test]
    fn a_delay_counts_with_the_longest_time_and_the_bypass_of_its_lanes() {
        use project::automation::AutoPoint;
        use project::model::{StripModel, Track};
        let lane = |values: &[f32]| AutoLane {
            muted: false,
            points: (0..)
                .zip(values)
                .map(|(tick, &value)| AutoPoint {
                    tick,
                    value,
                    hold: false,
                })
                .collect(),
        };
        let longest = |bypass, lanes: &[(&str, AutoLane)]| {
            let insert = InsertModel {
                kind: EffectKind::Delay,
                bypass,
                params: [("time_ms".to_owned(), 300.0)].into(),
                automation: lanes
                    .iter()
                    .map(|(key, lane)| ((*key).to_owned(), lane.clone()))
                    .collect(),
                ..InsertModel::default()
            };
            let strip = StripModel {
                inserts: vec![insert],
                ..StripModel::default()
            };
            let mut p = Project::default();
            p.tracks.push(Track {
                strip,
                ..Track::default()
            });
            (longest_delay_s(&p) * 1000.0).round()
        };
        let time = |values| [("time_ms", lane(values))];
        assert_eq!(longest(false, &time(&[100.0, 900.0, 200.0])), 900.0);
        assert_eq!(longest(false, &time(&[100.0])), 100.0, "not the knob's");
        let mut muted = lane(&[900.0]);
        muted.muted = true;
        assert_eq!(longest(false, &[("time_ms", muted)]), 300.0);
        let switched = |values| [(BYPASS_KEY, lane(values))];
        assert_eq!(longest(true, &switched(&[1.0, 0.0])), 300.0, "turned on");
        assert_eq!(longest(true, &switched(&[1.0])), 0.0);
        assert_eq!(longest(false, &switched(&[1.0])), 0.0, "not the knob's");
        assert_eq!(longest(true, &[]), 0.0);
    }

    #[test]
    fn only_a_deep_tremolo_counts_with_its_longest_cycle() {
        let insert = |params: &[(&str, f32)]| InsertModel {
            kind: EffectKind::Tremolo,
            params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
            ..InsertModel::default()
        };
        let cycle = |params: &[(&str, f32)]| tremolo_s(&insert(params), 60.0);
        let deep = |key, value| cycle(&[("depth", 1.0), (key, value)]);
        assert_eq!(deep("rate_hz", 0.5), Some(2.0));
        // 1/1 at 60 bpm.
        assert_eq!(deep("sync", 3.0), Some(4.0));
        assert_eq!(cycle(&[("depth", 0.85), ("rate_hz", 0.1)]), None);
        assert_eq!(deep("mode", 1.0), None, "a pan");
        assert_eq!(cycle(&[]), None, "the default depth");
    }

    #[test]
    fn a_synced_tremolo_counts_at_the_slowest_tempo() {
        use project::model::TempoPoint;
        let mut p = Project::default();
        p.timing.tempo = [(0, 120.0), (3840, 60.0), (7680, 240.0)]
            .map(|(tick, bpm)| TempoPoint { tick, bpm })
            .to_vec();
        p.mixer.master.inserts.push(InsertModel {
            kind: EffectKind::Tremolo,
            // 1/1, 4 s at 60 bpm.
            params: [("depth".to_owned(), 1.0), ("sync".to_owned(), 3.0)].into(),
            ..InsertModel::default()
        });
        assert_eq!(longest_tremolo_s(&p), 4.0);
    }

    #[test]
    fn the_fade_covers_the_last_50_ms_and_ends_at_zero() {
        let mut t = Tail::new(1000, 0.2);
        let gains: Vec<f32> = (0..200)
            .map(|_| {
                let mut frame = [1.0, -1.0];
                t.take(&mut frame);
                assert_eq!(frame[0], -frame[1]);
                frame[0]
            })
            .collect();
        assert!(gains[..150].iter().all(|&g| g == 1.0));
        assert_eq!(gains[150], 49.0 / 50.0);
        assert_eq!(gains[199], 0.0);
        assert!(gains[149..].windows(2).all(|w| w[1] < w[0]));
        assert!(t.is_over() && t.is_capped());
    }

    #[test]
    fn a_tail_that_went_quiet_or_was_not_wanted_is_not_capped() {
        assert!(!Tail::new(1000, 0.0).is_capped());
        let mut t = Tail::new(1000, 0.5);
        for _ in 0..500 {
            t.take(&mut [0.0, 0.0]);
        }
        assert!(t.is_over() && !t.is_capped());
    }
}
