use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::meter::MeterBank;

/// Why the device stream stopped or misbehaved. Stored as a `u32` so the cpal
/// error callback can report it without allocating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum StreamErrorCode {
    None = 0,
    DeviceChanged = 1,
    DeviceNotAvailable = 2,
    StreamInvalidated = 3,
    RealtimeDenied = 4,
    Other = 5,
}

impl StreamErrorCode {
    #[must_use]
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::None,
            1 => Self::DeviceChanged,
            2 => Self::DeviceNotAvailable,
            3 => Self::StreamInvalidated,
            4 => Self::RealtimeDenied,
            _ => Self::Other,
        }
    }

    /// True when the stream is dead and must be rebuilt. `Other` and the
    /// remaining codes are informational.
    #[must_use]
    pub fn is_fatal(self) -> bool {
        matches!(self, Self::DeviceNotAvailable | Self::StreamInvalidated)
    }
}

/// Engine-to-UI state published through atomics only (PLAN.md 2.2, 5.5).
///
/// Peaks (in [`MeterBank`]) and CPU load use `fetch_max` on the audio side and
/// `swap(0)` on the UI side, so the UI sees the true maximum since its last
/// read even at 60 fps. Peaks are non-negative floats, whose bit patterns order
/// like integers.
#[derive(Debug, Default)]
pub struct EngineShared {
    /// Level meters published once per callback.
    pub meters: MeterBank,
    cpu_load_x1000: AtomicU32,
    frames_rendered: AtomicU64,
    xruns: AtomicU32,
    stream_error: AtomicU32,
    non_finite_samples: AtomicU32,
    limiter_overshoots: AtomicU32,
    dropped_commands: AtomicU32,
    leaked_garbage: AtomicU32,
    playhead_ticks: AtomicI64,
    playing: AtomicBool,
    dropped_notes: AtomicU32,
    dropped_events: AtomicU32,
    rejected_scores: AtomicU32,
    count_in_ticks: AtomicI64,
    output_latency_frames: AtomicU32,
}

impl EngineShared {
    // ----- audio side -----

    /// `load` is callback wall time divided by the buffer's duration.
    pub fn publish_cpu_load(&self, load: f32) {
        self.cpu_load_x1000
            .fetch_max((load.max(0.0) * 1000.0) as u32, Relaxed);
    }

    pub fn add_frames(&self, frames: u64) {
        self.frames_rendered.fetch_add(frames, Relaxed);
    }

    pub fn note_xrun(&self) {
        self.xruns.fetch_add(1, Relaxed);
    }

    /// Once a fatal code is stored nothing overwrites it, not even another
    /// fatal one, so the first cause survives until the UI rebuilds the stream
    /// with a fresh `EngineShared`. Informational codes overwrite each other.
    /// Lock-free and allocation-free.
    pub fn set_stream_error(&self, code: StreamErrorCode) {
        let _ = self.stream_error.try_update(Relaxed, Relaxed, |cur| {
            (!StreamErrorCode::from_u32(cur).is_fatal()).then_some(code as u32)
        });
    }

    pub(crate) fn add_non_finite(&self, n: u32) {
        if n > 0 {
            self.non_finite_samples.fetch_add(n, Relaxed);
        }
    }

    pub(crate) fn add_limiter_overshoots(&self, n: u32) {
        if n > 0 {
            self.limiter_overshoots.fetch_add(n, Relaxed);
        }
    }

    /// A retired value that was leaked because both the garbage queue and the
    /// pending ring were full.
    pub(crate) fn note_leaked_garbage(&self) {
        self.leaked_garbage.fetch_add(1, Relaxed);
    }

    /// Publishes the playhead (ticks, negative during a count-in) and whether
    /// the transport is playing. Once per block.
    pub fn publish_transport(&self, playhead_ticks: i64, playing: bool) {
        self.playhead_ticks.store(playhead_ticks, Relaxed);
        self.playing.store(playing, Relaxed);
    }

    pub(crate) fn publish_count_in(&self, ticks_left: i64) {
        self.count_in_ticks.store(ticks_left, Relaxed);
    }

    /// Frames between a data callback and the moment its audio is heard, 0 if
    /// the host does not say. Once per callback.
    pub fn publish_output_latency(&self, frames: u32) {
        self.output_latency_frames.store(frames, Relaxed);
    }

    pub(crate) fn add_dropped_notes(&self, n: u32) {
        if n > 0 {
            self.dropped_notes.fetch_add(n, Relaxed);
        }
    }

    pub(crate) fn note_dropped_event(&self) {
        self.dropped_events.fetch_add(1, Relaxed);
    }

    pub(crate) fn note_rejected_score(&self) {
        self.rejected_scores.fetch_add(1, Relaxed);
    }

    // ----- UI side -----

    /// Highest master sample peak since the last call (linear, 0..=1).
    pub fn take_master_peak(&self) -> f32 {
        let r = self.meters.master().take();
        r.peak_l.max(r.peak_r)
    }

    /// Highest callback load since the last call (1.0 = the whole buffer duration).
    pub fn take_cpu_load(&self) -> f32 {
        self.cpu_load_x1000.swap(0, Relaxed) as f32 / 1000.0
    }

    #[must_use]
    pub fn frames_rendered(&self) -> u64 {
        self.frames_rendered.load(Relaxed)
    }

    #[must_use]
    pub fn xruns(&self) -> u32 {
        self.xruns.load(Relaxed)
    }

    #[must_use]
    pub fn stream_error(&self) -> StreamErrorCode {
        StreamErrorCode::from_u32(self.stream_error.load(Relaxed))
    }

    /// Clears `code` if it is still the current value. Used by the UI for
    /// informational codes, so a newer code is never lost.
    pub fn acknowledge_stream_error(&self, code: StreamErrorCode) {
        let _ = self
            .stream_error
            .compare_exchange(code as u32, 0, Relaxed, Relaxed);
    }

    /// NaN or infinite samples replaced by silence before the master limiter.
    #[must_use]
    pub fn non_finite_samples(&self) -> u32 {
        self.non_finite_samples.load(Relaxed)
    }

    /// Samples where the limiter's final clamp caught more than rounding error.
    #[must_use]
    pub fn limiter_overshoots(&self) -> u32 {
        self.limiter_overshoots.load(Relaxed)
    }

    /// Commands the UI could not enqueue because the queue was full.
    #[must_use]
    pub fn dropped_commands(&self) -> u32 {
        self.dropped_commands.load(Relaxed)
    }

    /// Values the audio thread had to leak because the UI did not call
    /// `collect_garbage` often enough. Should stay 0.
    #[must_use]
    pub fn leaked_garbage(&self) -> u32 {
        self.leaked_garbage.load(Relaxed)
    }

    /// The playhead in ticks, derived from the engine's frame counter. Negative
    /// during a count-in.
    #[must_use]
    pub fn playhead_ticks(&self) -> i64 {
        self.playhead_ticks.load(Relaxed)
    }

    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing.load(Relaxed)
    }

    /// Ticks left of the count-in, 0 when there is none. The playhead stays
    /// at the start position meanwhile.
    #[must_use]
    pub fn count_in_ticks(&self) -> i64 {
        self.count_in_ticks.load(Relaxed)
    }

    /// The device's output latency in frames as last published, 0 if unknown.
    #[must_use]
    pub fn output_latency_frames(&self) -> u32 {
        self.output_latency_frames.load(Relaxed)
    }

    /// Notes the sequencer dropped because a track's event list (1024 per
    /// block) or active-note table (160) was full.
    #[must_use]
    pub fn dropped_notes(&self) -> u32 {
        self.dropped_notes.load(Relaxed)
    }

    /// Events dropped because the engine-to-UI event queue was full.
    #[must_use]
    pub fn dropped_events(&self) -> u32 {
        self.dropped_events.load(Relaxed)
    }

    /// Scores refused because they had no tempo or another sample rate.
    #[must_use]
    pub fn rejected_scores(&self) -> u32 {
        self.rejected_scores.load(Relaxed)
    }

    pub(crate) fn note_dropped_command(&self) {
        self.dropped_commands.fetch_add(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::MeterAcc;

    fn publish(s: &EngineShared, l: f32, r: f32) {
        let mut acc = MeterAcc::default();
        acc.add_block(&[l; dsp::BLOCK], &[r; dsp::BLOCK]);
        s.meters.master().publish(&mut acc);
    }

    use StreamErrorCode as C;

    fn error_after(codes: &[C]) -> C {
        let s = EngineShared::default();
        for &c in codes {
            s.set_stream_error(c);
        }
        s.stream_error()
    }

    #[test]
    fn fatal_codes_are_sticky() {
        assert_eq!(
            [
                error_after(&[C::DeviceNotAvailable, C::RealtimeDenied]),
                error_after(&[C::DeviceNotAvailable, C::StreamInvalidated]),
                error_after(&[C::DeviceChanged, C::StreamInvalidated]),
                error_after(&[C::DeviceChanged, C::RealtimeDenied]),
            ],
            [
                C::DeviceNotAvailable,
                C::DeviceNotAvailable,
                C::StreamInvalidated,
                C::RealtimeDenied,
            ]
        );
    }

    #[test]
    fn acknowledge_clears_only_matching_code() {
        let s = EngineShared::default();
        s.set_stream_error(C::DeviceChanged);
        s.acknowledge_stream_error(C::RealtimeDenied);
        assert_eq!(s.stream_error(), C::DeviceChanged);
        s.acknowledge_stream_error(C::DeviceChanged);
        assert_eq!(s.stream_error(), C::None);
    }

    #[test]
    fn is_fatal_table() {
        let all = [
            C::None,
            C::DeviceChanged,
            C::DeviceNotAvailable,
            C::StreamInvalidated,
            C::RealtimeDenied,
            C::Other,
        ];
        assert_eq!(
            all.map(C::is_fatal),
            [false, false, true, true, false, false]
        );
    }

    #[test]
    fn peak_is_max_since_last_take() {
        let s = EngineShared::default();
        for p in [0.2, 0.9, 0.1, 0.5] {
            publish(&s, p, p / 2.0);
        }
        assert_eq!(s.take_master_peak(), 0.9);
        assert_eq!(s.take_master_peak(), 0.0);
        publish(&s, f32::NAN, 0.0); // NaN never becomes a peak
        assert_eq!(s.take_master_peak(), 0.0);
        publish(&s, 0.1, 0.7); // the larger channel wins
        assert_eq!(s.take_master_peak(), 0.7);
    }

    #[test]
    fn cpu_load_round_trip() {
        let s = EngineShared::default();
        s.publish_cpu_load(0.25);
        s.publish_cpu_load(0.125);
        assert!((s.take_cpu_load() - 0.25).abs() < 1e-3);
    }
}
