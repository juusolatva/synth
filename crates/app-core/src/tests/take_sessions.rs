//! Recording: random takes into random songs keep the project sound, and each
//! pass is one undo step.

use std::collections::BTreeSet;

use project::History;
use project::edit::Edit;
use project::ids::{ClipId, PatternId};
use project::model::{Clip, Pattern, Project, TempoPoint};
use project::timing::{Tick, tempo_segments};
use project::validate::validate_and_normalize;
use proptest::collection::vec;
use proptest::prelude::*;

use crate::coalesce::take_key;
use crate::take::{KeyEvent, Moment, Take, TakeNote, TakeRules};
use crate::take_place::Placer;

/// One clip and the gap before it, in 1/16 steps.
#[derive(Debug, Clone)]
struct ClipPlan {
    gap: Tick,
    clip: Tick,
    pattern: Tick,
    offset: Tick,
    swing: f32,
}

#[derive(Debug, Clone)]
struct Session {
    clips: Vec<ClipPlan>,
    /// Loop `(start, length)` in 1/16 steps.
    loop_steps: Option<(Tick, Tick)>,
    record_start: Tick,
    bpm: (f32, f32),
    latency_frames: i64,
    quantize: bool,
    snap: Tick,
    /// `(ticks later, pitch, velocity)`.
    keys: Vec<(Tick, u8, u8)>,
}

fn clip_plan() -> impl Strategy<Value = ClipPlan> {
    (0..20_i64, 1..40_i64, 1..24_i64, 0..3_i64, 0..3_u8).prop_map(
        |(gap, clip, pattern, offset, swing)| ClipPlan {
            gap,
            clip,
            pattern,
            offset,
            swing: f32::from(swing) / 2.0,
        },
    )
}

fn session() -> impl Strategy<Value = Session> {
    let song = (
        vec(clip_plan(), 0..3),
        proptest::option::of((0..24_i64, 1..40_i64)),
        0..3000_i64,
    );
    let timing = (
        (60.0..200.0_f32, 60.0..200.0_f32),
        0..12_000_i64,
        any::<bool>(),
        prop_oneof![Just(60), Just(240), Just(960)],
    );
    let keys = vec((0..900_i64, 60..63_u8, 0..3_u8), 1..60);
    (song, timing, keys).prop_map(
        |((clips, loop_steps, record_start), (bpm, latency_frames, quantize, snap), keys)| {
            Session {
                clips,
                loop_steps,
                record_start,
                bpm,
                latency_frames,
                quantize,
                snap,
                keys,
            }
        },
    )
}

const STEP: Tick = 240;

fn song(session: &Session) -> Project {
    let mut p = crate::default_song();
    p.patterns.clear();
    p.tracks[0].clips.clear();
    let mut at = 0;
    for (i, plan) in session.clips.iter().enumerate() {
        let id = PatternId(10 + u32::try_from(i).unwrap());
        p.patterns.push(Pattern {
            id,
            name: format!("P{i}"),
            length: plan.pattern * STEP,
            swing: plan.swing,
            ..Pattern::default()
        });
        at += plan.gap * STEP;
        p.tracks[0].clips.push(Clip {
            id: ClipId(100 + i as u64),
            pattern: id,
            start: at,
            length: plan.clip * STEP,
            offset: plan.offset * STEP,
            ..Clip::default()
        });
        at += plan.clip * STEP;
    }
    validate_and_normalize(&mut p).unwrap();
    p
}

fn rules(session: &Session) -> TakeRules {
    let points = [
        TempoPoint {
            tick: 0,
            bpm: session.bpm.0,
        },
        TempoPoint {
            tick: 4000,
            bpm: session.bpm.1,
        },
    ];
    TakeRules {
        record_start: session.record_start,
        loop_region: session
            .loop_steps
            .map(|(from, length)| (from * STEP, (from + length) * STEP)),
        half_beat: 480,
        latency_frames: session.latency_frames,
        tempo: tempo_segments(&points, 48_000),
        snap: session.snap,
        quantize: session.quantize,
    }
}

/// A running take and what it has written.
struct Run {
    project: Project,
    history: History,
    take: Take,
    placer: Placer,
    now: Moment,
    /// When the last note was written, in ms.
    clock: u64,
    /// Passes that wrote something.
    written: BTreeSet<u32>,
}

impl Run {
    fn new(session: &Session) -> Self {
        let project = song(session);
        let rules = rules(session);
        let mut placer = Placer::new(project.tracks[0].id);
        placer.follow(&rules);
        let now = Moment {
            pass: 0,
            tick: rules.record_start,
        };
        Self {
            project,
            history: History::new(),
            take: Take::new(0, rules),
            placer,
            now,
            clock: 0,
            written: BTreeSet::new(),
        }
    }

    /// Moves the playhead on, wrapping at the loop end.
    fn advance(&mut self, ticks: Tick) {
        let mut tick = self.now.tick + ticks;
        let crossed = |&(_, to): &(Tick, Tick)| (self.now.tick + 1..=tick).contains(&to);
        if let Some((from, to)) = self.take.rules.loop_region.filter(crossed) {
            tick = from + (tick - to) % (to - from);
            self.now.pass += 1;
            let (project, placer) = (&self.project, &self.placer);
            let grid = |t| placer.on_grid(project, t);
            self.take.wrapped(self.now.pass, &grid);
        }
        self.now.tick = tick;
    }

    fn commit(&mut self, notes: &[TakeNote]) {
        for note in notes {
            let edits = self.placer.place(&mut self.project, note).unwrap();
            if edits.is_empty() {
                continue;
            }
            let key = Some(take_key(u64::from(note.closed_in)));
            // Far apart in time: the key alone makes a pass one step.
            self.clock += 10_000;
            self.project
                .edit(
                    &mut self.history,
                    "Record",
                    Edit::Group(edits),
                    key,
                    self.clock,
                )
                .unwrap();
            self.written.insert(note.closed_in);
        }
    }

    fn play(&mut self, keys: &[(Tick, u8, u8)]) {
        for &(later, pitch, vel) in keys {
            self.advance(later);
            let event = KeyEvent {
                at: self.now,
                track: 0,
                pitch,
                vel: vel * 40,
                gated: vel == 2,
            };
            let (project, placer) = (&self.project, &self.placer);
            self.take.key(event, &|t| placer.on_grid(project, t));
            let due = self.take.due(self.now, |n| placer.heard(project, n));
            self.commit(&due);
        }
        let (project, placer) = (&self.project, &self.placer);
        self.take.ended(self.now, &|t| placer.on_grid(project, t));
        let rest = self.take.drain();
        self.commit(&rest);
    }
}

/// Every note is inside its pattern and none overlaps another of its pitch.
fn check_notes(pattern: &Pattern) -> Result<(), TestCaseError> {
    for (i, a) in pattern.notes.iter().enumerate() {
        prop_assert!(a.start >= 0 && a.length >= 1, "{a:?}");
        prop_assert!(
            a.start + a.length <= pattern.length,
            "{a:?} in {}",
            pattern.length
        );
        for b in pattern.notes[i + 1..].iter().filter(|b| b.pitch == a.pitch) {
            let apart = a.start + a.length <= b.start || b.start + b.length <= a.start;
            prop_assert!(apart, "{a:?} and {b:?}");
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn a_take_keeps_the_song_sound_and_undoes_by_pass(session in session()) {
        let before = song(&session);
        let mut run = Run::new(&session);
        run.play(&session.keys);
        for pattern in &run.project.patterns {
            check_notes(pattern)?;
        }
        let mut checked = run.project.clone();
        prop_assert_eq!(validate_and_normalize(&mut checked), Ok(()));
        prop_assert_eq!(&checked, &run.project, "nothing was clamped");
        prop_assert_eq!(run.history.undo_len(), run.written.len());
        while let Some(undone) = run.history.undo(&mut run.project) {
            prop_assert!(undone.is_ok());
        }
        prop_assert_eq!(&run.project, &before);
    }
}
