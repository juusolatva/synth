//! The instrument interface the engine drives (PLAN.md 3.1).

use dsp::StereoBuf;
use project::ids::ParamId;

use crate::synth::SynthPatch;

/// Something that turns timed note events into audio. Boxed once at setup and
/// driven from the audio thread, so every method must be real-time safe.
pub trait Instrument: Send + std::fmt::Debug {
    /// Applies a parameter change immediately (outside the event stream).
    fn set_param(&mut self, id: ParamId, value: f32);
    /// Renders one block, *adding* into `out`. `events` are sorted by frame,
    /// and each takes effect exactly at its frame.
    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf);
    /// Applies one event immediately, exactly as if it were a frame-0 event of
    /// the next [`render`](Self::render). The engine uses it to flush the
    /// events collected so far before a patch swap, which keeps "note-on, new
    /// patch, note-on" in order.
    fn handle(&mut self, event: NoteEvent);
    /// Replaces the whole patch live (already compiled). Sounding notes keep
    /// playing with the new settings. Default: ignored, for instruments that
    /// have no single patch (drum kits).
    fn set_patch(&mut self, _patch: &SynthPatch) {}
    /// The patch the instrument is playing now, `SetParam` edits included.
    /// `None` for instruments that have no patch. The audio thread calls it, so
    /// it must not allocate.
    fn live_patch(&self) -> Option<SynthPatch> {
        None
    }
    /// Replaces the patch of one drum pad live (already compiled). Default:
    /// ignored, for instruments without pads.
    fn set_pad_patch(&mut self, _pad: u8, _patch: &SynthPatch) {}
    /// Like [`live_patch`](Self::live_patch), for one drum pad.
    fn live_pad_patch(&self, _pad: u8) -> Option<SynthPatch> {
        None
    }
    /// Sets the choke group of one drum pad (0 is none) for the hits to come.
    /// Default: ignored, for instruments without pads.
    fn set_pad_choke(&mut self, _pad: u8, _group: u8) {}
    /// The choke group of one drum pad. For tests and diagnostics.
    fn pad_choke(&self, _pad: u8) -> Option<u8> {
        None
    }
    /// Sets which drum pads (bit `pad`) render into their own buffers,
    /// read back with [`pad_output`](Self::pad_output), instead of adding
    /// into `out`. The engine calls it before every [`render`](Self::render).
    /// Default: ignored, for instruments without pads.
    fn set_split(&mut self, _mask: u16) {}
    /// What a split pad played in the last [`render`](Self::render); `None`
    /// for a pad that is not split.
    fn pad_output(&self, _pad: u8) -> Option<&StereoBuf> {
        None
    }
    /// Gives the full list of parameters that automation lanes drive now,
    /// `(synth parameter index, value)`, with the pad bits for a drum kit. It
    /// is played over the patch, which `set_param` and the patch swaps still
    /// change and `live_patch` still reports: a parameter that is not listed
    /// is back at its knob. The audio thread calls it once per block, before
    /// [`render`](Self::render). Default: ignored.
    fn set_lanes(&mut self, _lanes: &[(u16, f32)]) {}
    /// The lane value over parameter `param`. For tests and diagnostics.
    fn lane_value(&self, _param: u16) -> Option<f32> {
        None
    }
    /// Says where the song is, for tempo-synced modulation. The audio thread
    /// calls it once per block, before [`render`](Self::render). Default:
    /// ignored.
    fn set_clock(&mut self, _clock: &BeatClock) {}
    /// The transport starts: whatever picks between takes of a sound by
    /// counting hits starts over, so that playback repeats. The audio thread
    /// calls it. Default: nothing to restart.
    fn restart_variations(&mut self) {}
    /// Releases every note quickly (no click) and forgets held keys.
    fn all_notes_off(&mut self);
}

/// Where the song is, for one 64-frame block. It is worked out anew for every
/// block from the engine's frame position, so nothing accumulates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatClock {
    pub bpm: f32,
    /// The song is playing or counting in: `tick` moves with the frames.
    pub running: bool,
    /// The song position at frame 0, in ticks. Negative before the song.
    pub tick: f64,
    pub ticks_per_frame: f64,
    /// The frame where the loop wraps inside this block, and the tick there.
    pub wrap: Option<(u16, f64)>,
}

impl BeatClock {
    /// The song position at frame `frame` of the block, in ticks. It only
    /// means something while the song runs.
    #[must_use]
    pub fn tick_at(&self, frame: usize) -> f64 {
        let (from, tick) = match self.wrap {
            Some((at, tick)) if frame >= usize::from(at) => (usize::from(at), tick),
            _ => (0, self.tick),
        };
        tick + (frame - from) as f64 * self.ticks_per_frame
    }
}

impl Default for BeatClock {
    /// Stopped at 120 bpm, for an instrument that no engine drives.
    fn default() -> Self {
        Self {
            bpm: 120.0,
            running: false,
            tick: 0.0,
            ticks_per_frame: 0.0,
            wrap: None,
        }
    }
}

/// An event at a frame offset inside the current 64-frame block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedEvent {
    /// `0..BLOCK`. Larger values are treated as the end of the block.
    pub frame: u16,
    pub event: NoteEvent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEvent {
    /// Velocity 0 is a note-off.
    On {
        pitch: u8,
        vel: u8,
    },
    Off {
        pitch: u8,
    },
    /// Panic: quick release of everything.
    AllOff,
    /// A parameter change, in order with the notes around it.
    Param {
        id: ParamId,
        value: f32,
    },
}
