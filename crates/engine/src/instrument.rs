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
    /// Releases every note quickly (no click) and forgets held keys.
    fn all_notes_off(&mut self);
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
