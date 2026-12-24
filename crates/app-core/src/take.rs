//! Recording, first half: the keys of a take become notes on the song's
//! timeline. Latency, the record start and the loop boundary are dealt with
//! here; where a note goes in the project is `take_place`. Nothing here knows
//! the app or the engine.

use project::timing::{TempoSeg, Tick, frame_of, tick_of};

/// The shortest recorded note, 1/64.
pub(crate) const MIN_LENGTH: Tick = 60;
/// A note this close before the loop end (1/32) was meant for the loop start.
pub(crate) const EARLY_DOWNBEAT: Tick = 120;

/// The song tick a start at a song tick is written to when quantizing:
/// `Placer::on_grid`.
pub(crate) type Grid<'a> = &'a dyn Fn(Tick) -> Tick;

/// What a take measures notes by. It may change while the take runs.
#[derive(Debug, Clone)]
pub(crate) struct TakeRules {
    /// Where recording began.
    pub record_start: Tick,
    pub loop_region: Option<(Tick, Tick)>,
    /// How early a note may be and still count as played at the record start.
    pub half_beat: Tick,
    /// How many frames after the music the player hears it and answers.
    pub latency_frames: i64,
    /// The song's tempo segments, not empty.
    pub tempo: Vec<TempoSeg>,
    /// The Pattern screen's snap: the length of a gated note.
    pub snap: Tick,
    /// Whether starts are snapped too.
    pub quantize: bool,
}

impl TakeRules {
    /// `tick` moved earlier by the latency, through frames so that tempo
    /// changes count.
    fn compensated(&self, tick: Tick) -> Tick {
        tick_of(
            frame_of(tick, &self.tempo).saturating_sub(self.latency_frames),
            &self.tempo,
        )
    }

    /// Whether a note starting at `start` belongs to the next pass's start.
    fn early_downbeat(&self, start: Tick) -> bool {
        self.loop_region.is_some_and(|(from, to)| {
            let window = (to - EARLY_DOWNBEAT).max(from)..to;
            window.contains(&start)
        })
    }

    /// The pass and tick a compensated start counts as, or `None` if it was
    /// too long before the recording.
    fn settle(&self, open: &Open, grid: Grid) -> Option<Moment> {
        let at = open.unwrapped();
        self.at_record_start(at)
            .map(|at| self.at_loop_start(at, grid))
    }

    /// The loop, if the latency carried a key at `tick` back over its start.
    fn carried_over(&self, tick: Tick) -> Option<(Tick, Tick)> {
        self.loop_region
            .filter(|&(from, to)| to > from && tick >= from && self.compensated(tick) < from)
    }

    /// A start a little before the recording counts as its first tick.
    fn at_record_start(&self, mut at: Moment) -> Option<Moment> {
        let early = at.pass == 0 && at.tick < self.record_start;
        if early {
            if self.record_start - at.tick > self.half_beat {
                return None;
            }
            at.tick = self.record_start;
        }
        Some(at)
    }

    /// Whether a start is just before the loop end, or quantizing rounds it
    /// to it.
    fn belongs_to_next_pass(&self, start: Tick, grid: Grid) -> bool {
        self.loop_region.is_some_and(|(_, to)| {
            start < to && (self.early_downbeat(start) || (self.quantize && grid(start) >= to))
        })
    }

    /// Such a start is the loop start of the next pass.
    fn at_loop_start(&self, at: Moment, grid: Grid) -> Moment {
        match self.loop_region {
            Some((from, _)) if self.belongs_to_next_pass(at.tick, grid) => Moment {
                pass: at.pass + 1,
                tick: from,
            },
            _ => at,
        }
    }
}

/// A point of a take: the loop pass, then the song tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Moment {
    pub pass: u32,
    pub tick: Tick,
}

/// A key going down or up (`vel` 0), as the engine reports it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct KeyEvent {
    pub at: Moment,
    /// The track's slot.
    pub track: u8,
    pub pitch: u8,
    pub vel: u8,
    /// The key has no release of its own: the note is one snap long.
    pub gated: bool,
}

/// A key that is down.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// Compensated.
    at: Moment,
    /// The loop whose start `at` lies before although the key belongs after
    /// it: it was played or kept in that loop, not before the loop.
    carried: Option<(Tick, Tick)>,
    velocity: u8,
    gated: bool,
}

impl Open {
    /// The start in the pass it was carried out of.
    fn unwrapped(&self) -> Moment {
        let mut at = self.at;
        if let Some((from, to)) = self.carried {
            while at.pass > 0 && at.tick < from {
                at.tick += to - from;
                at.pass -= 1;
            }
        }
        at
    }
}

/// How an open note ends.
#[derive(Debug, Clone, Copy)]
enum End {
    /// The key went up, or recording ended, at this tick.
    Played(Tick),
    /// The loop wrapped under the key.
    Wrap(Tick),
}

/// A finished note that is not in the project yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TakeNote {
    /// The pass whose undo step it belongs to.
    pub closed_in: u32,
    /// Where it starts.
    pub at: Moment,
    pub length: Tick,
    pub pitch: u8,
    pub velocity: u8,
}

/// The notes of the running take.
#[derive(Debug)]
pub(crate) struct Take {
    slot: u8,
    pub rules: TakeRules,
    open: [Option<Open>; 128],
    /// Ordered by `closed_in`, else as they were closed.
    pending: Vec<TakeNote>,
}

impl Take {
    pub fn new(slot: u8, rules: TakeRules) -> Self {
        Self {
            slot,
            rules,
            open: [None; 128],
            pending: Vec::new(),
        }
    }

    /// A key event. Those of other tracks are ignored, as is a release with
    /// nothing open. A second press ends the first note there.
    pub fn key(&mut self, event: KeyEvent, grid: Grid) {
        if event.track != self.slot {
            return;
        }
        let pitch = event.pitch.min(127);
        self.wrap(pitch, event.at.pass, grid);
        self.close(pitch, End::Played(event.at.tick), grid);
        if event.vel > 0 {
            self.open[usize::from(pitch)] = Some(Open {
                at: Moment {
                    pass: event.at.pass,
                    tick: self.rules.compensated(event.at.tick),
                },
                carried: self.rules.carried_over(event.at.tick),
                velocity: event.vel.min(127),
                gated: event.gated,
            });
        }
    }

    /// The loop wrapped into `pass`: notes held from before end at the loop
    /// end.
    pub fn wrapped(&mut self, pass: u32, grid: Grid) {
        for pitch in 0..128 {
            self.wrap(pitch, pass, grid);
        }
    }

    /// Recording ended at `at`: every open note ends there.
    pub fn ended(&mut self, at: Moment, grid: Grid) {
        self.wrapped(at.pass, grid);
        for pitch in 0..128 {
            self.close(pitch, End::Played(at.tick), grid);
        }
    }

    /// Takes the notes the playhead has passed, so that none of them sounds a
    /// second time when it enters the score. `heard` is the tick a note will
    /// play at. A pass's notes all go before any of the next pass's.
    pub fn due(&mut self, now: Moment, heard: impl Fn(&TakeNote) -> Tick) -> Vec<TakeNote> {
        let passed: Vec<bool> = self
            .pending
            .iter()
            .map(|note| {
                let tick = heard(note);
                Moment { tick, ..note.at } < now
            })
            .collect();
        let waiting = self
            .pending
            .iter()
            .zip(&passed)
            .find(|(_, passed)| !**passed);
        let last = waiting.map_or(u32::MAX, |(note, _)| note.closed_in);
        let mut passed = passed.into_iter();
        let (due, kept) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|note| passed.next() == Some(true) && note.closed_in <= last);
        self.pending = kept;
        due
    }

    /// Takes every finished note, for the end of the take.
    pub fn drain(&mut self) -> Vec<TakeNote> {
        std::mem::take(&mut self.pending)
    }

    /// The wrap into `pass` as it affects one pitch. A key whose note belongs
    /// to the new pass stays down.
    fn wrap(&mut self, pitch: u8, pass: u32, grid: Grid) {
        let Some((from, to)) = self.rules.loop_region else {
            return;
        };
        let held = &mut self.open[usize::from(pitch)];
        let Some(open) = held.as_mut().filter(|open| open.at.pass < pass) else {
            return;
        };
        if self.rules.belongs_to_next_pass(open.at.tick, grid) {
            open.at = Moment {
                pass,
                tick: open.at.tick - (to - from),
            };
            open.carried = Some((from, to));
        } else {
            self.close(pitch, End::Wrap(to), grid);
        }
    }

    fn close(&mut self, pitch: u8, end: End, grid: Grid) {
        let Some(open) = self.open[usize::from(pitch)].take() else {
            return;
        };
        let end = match end {
            End::Played(tick) => self.rules.compensated(tick),
            End::Wrap(tick) => tick,
        };
        let length = if open.gated {
            self.rules.snap
        } else {
            end - open.at.tick
        };
        let Some(at) = self.rules.settle(&open, grid) else {
            return;
        };
        let room = match self.rules.loop_region {
            Some((_, to)) if at.tick < to => to - at.tick,
            _ => Tick::MAX,
        };
        let note = TakeNote {
            closed_in: open.at.pass,
            at,
            length: length.min(room).max(MIN_LENGTH),
            pitch,
            velocity: open.velocity,
        };
        let index = self
            .pending
            .partition_point(|n| n.closed_in <= note.closed_in);
        self.pending.insert(index, note);
    }
}
