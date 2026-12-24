//! Audio supervision: detects a lost stream (a fatal error flag or a stalled
//! callback), reopens it with backoff and fallbacks, and resumes the
//! transport (PLAN.md 2.6).

use std::fmt;

use engine::{Command, StreamErrorCode, TransportCmd};
use project::timing::Tick;

use crate::app::{App, Audio, AudioState};
use crate::audio_backend::{AudioBackend, Fallback, OpenedAudio};

/// Longest error text kept for the transport bar.
const MAX_ERROR_CHARS: usize = 160;

/// Why the stream is considered lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossReason {
    /// A fatal code from the stream's error callback.
    Stream(StreamErrorCode),
    /// The callback stopped advancing without raising an error.
    Stalled,
    /// `:audio-restart`.
    Manual,
}

impl fmt::Display for LossReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream(code) => write!(f, "{code:?}"),
            Self::Stalled => f.write_str("stalled"),
            Self::Manual => f.write_str("restart"),
        }
    }
}

/// Where the transport was when the stream was lost.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resume {
    pub tick: Tick,
    pub playing: bool,
}

impl Resume {
    /// Stopped at the start, for a stream that never ran.
    pub(crate) const STOPPED: Self = Self {
        tick: 0,
        playing: false,
    };
}

/// Timing of loss detection and recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryPolicy {
    /// A flat frame counter for this long (UI time) means a stalled stream.
    pub stall_ms: u64,
    /// A stream that never rendered is only judged this long after opening.
    pub startup_grace_ms: u64,
    /// A rebuilt stream must run this long before the backoff resets.
    pub stable_ms: u64,
    /// A larger gap between two polls (a stalled UI) resets the stall timer.
    pub max_poll_gap_ms: u64,
    /// The user chose the output explicitly (`--device` or `--host`): recovery
    /// only ever retries it and never falls back to a default output.
    pub pinned: bool,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self {
            stall_ms: 2000,
            startup_grace_ms: 5000,
            stable_ms: 10_000,
            max_poll_gap_ms: 250,
            pinned: false,
        }
    }
}

/// Polls with a flat frame counter before a stall counts.
const MIN_FLAT_POLLS: u32 = 3;

impl RecoveryPolicy {
    /// The wait after the `failures`-th failure of a recovery.
    #[must_use]
    pub fn backoff_ms(failures: u32) -> u64 {
        match failures {
            0 => 0,
            1 => 250,
            2 => 500,
            3 => 1000,
            4 => 2000,
            5 => 4000,
            _ => 5000,
        }
    }

    /// The output to try once `failures` attempts have failed: the requested
    /// one four times, then the default device, then the system default, and
    /// from the 6th failure on the requested one again every 4th attempt.
    /// A pinned output is the only one ever tried.
    #[must_use]
    pub fn fallback_for(&self, failures: u32) -> Fallback {
        if self.pinned {
            return Fallback::Requested;
        }
        match failures {
            0..=3 => Fallback::Requested,
            4 | 5 => Fallback::DefaultDevice,
            n if n % 4 == 0 => Fallback::Requested,
            _ => Fallback::SystemDefault,
        }
    }
}

/// Detects a callback that stopped advancing, robust against a stalled UI.
#[derive(Debug)]
pub(crate) struct Watchdog {
    opened_ms: u64,
    grace_end_ms: Option<u64>,
    last_poll_ms: u64,
    last_frames: u64,
    advanced: bool,
    flat_polls: u32,
    flat_ms: u64,
}

impl Watchdog {
    pub fn new(now_ms: u64) -> Self {
        Self {
            opened_ms: now_ms,
            grace_end_ms: None,
            last_poll_ms: now_ms,
            last_frames: 0,
            advanced: false,
            flat_polls: 0,
            flat_ms: 0,
        }
    }

    pub fn opened_ms(&self) -> u64 {
        self.opened_ms
    }

    /// Whether the stream has rendered anything yet.
    pub fn has_rendered(&self) -> bool {
        self.advanced
    }

    /// Records one poll; true when the stream counts as stalled.
    pub fn poll(&mut self, now_ms: u64, frames: u64, policy: &RecoveryPolicy) -> bool {
        let gap = now_ms.saturating_sub(self.last_poll_ms);
        self.last_poll_ms = now_ms;
        if frames != self.last_frames {
            self.last_frames = frames;
            self.advanced = true;
            self.reset_flat();
            return false;
        }
        if gap > policy.max_poll_gap_ms {
            // The UI was away (suspend, SIGTSTP): that says nothing about the stream.
            let end = self.grace_end(policy) + gap;
            self.grace_end_ms = Some(end);
            self.reset_flat();
            return false;
        }
        self.flat_polls += 1;
        self.flat_ms += gap;
        self.flat_polls >= MIN_FLAT_POLLS && self.is_overdue(now_ms, policy)
    }

    fn reset_flat(&mut self) {
        self.flat_polls = 0;
        self.flat_ms = 0;
    }

    fn grace_end(&self, policy: &RecoveryPolicy) -> u64 {
        self.grace_end_ms
            .unwrap_or(self.opened_ms + policy.startup_grace_ms)
    }

    fn is_overdue(&self, now_ms: u64, policy: &RecoveryPolicy) -> bool {
        if self.advanced {
            self.flat_ms >= policy.stall_ms
        } else {
            now_ms >= self.grace_end(policy)
        }
    }
}

/// Frames the engine renders after a `Seek` was queued before the seek has
/// surely been applied (commands drain at 64-frame block boundaries).
const SEEK_APPLIED_FRAMES: u64 = 128;

/// What a rebuilt stream remembers about the recovery that opened it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rebuilt {
    /// Failed attempts of that recovery (not reset until the stream is stable).
    pub failures: u32,
    /// Where it resumed, kept in case it never renders.
    pub resume: Resume,
}

/// An audio stream that was lost and is being reopened.
#[derive(Debug)]
pub(crate) struct Recovery {
    pub reason: LossReason,
    pub failures: u32,
    pub next_try_ms: u64,
    pub resume: Resume,
    pub xruns_base: u32,
    pub last_error: Option<String>,
}

/// What a new stream inherits from the one it replaces.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reattach {
    pub resume: Resume,
    pub xruns_base: u32,
    pub fallback: Fallback,
    pub failures: u32,
    /// The stream is the first one since a startup failure, not a rebuild.
    pub first_start: bool,
}

impl Reattach {
    /// A first open after a startup failure: nothing to carry over.
    fn fresh() -> Self {
        Self {
            resume: Resume::STOPPED,
            xruns_base: 0,
            fallback: Fallback::Requested,
            failures: 0,
            first_start: true,
        }
    }
}

impl Recovery {
    fn attach(&self, fallback: Fallback) -> Reattach {
        Reattach {
            resume: self.resume,
            xruns_base: self.xruns_base,
            fallback,
            failures: self.failures,
            first_start: false,
        }
    }
}

fn bounded(text: &str) -> String {
    text.chars().take(MAX_ERROR_CHARS).collect()
}

impl Audio {
    /// Where to resume: the engine's last published transport state, or the
    /// one this stream was started with if it never rendered. It plays only
    /// if the engine was playing and the app still wants it: a Stop pressed
    /// after the callback died never reached the engine, and recovery must
    /// never start playback on its own.
    pub(crate) fn resume_point(&self, app_playing: bool) -> Resume {
        let mut engine = match self.rebuilt {
            Some(r) if !self.watchdog.has_rendered() => r.resume,
            _ => Resume {
                tick: self.handle.shared.playhead_ticks().max(0),
                playing: self.handle.shared.is_playing(),
            },
        };
        // A Seek the dead callback never applied (Home pressed before the
        // loss was noticed) still wins over the stale shared playhead.
        if let Some(seek) = self.pending_seek
            && self.handle.shared.frames_rendered() < seek.frames + SEEK_APPLIED_FRAMES
        {
            engine.tick = seek.tick.max(0);
        }
        Resume {
            playing: engine.playing && app_playing,
            ..engine
        }
    }

    fn xruns_total(&self) -> u32 {
        self.xruns_base + self.handle.shared.xruns()
    }
}

impl App {
    /// A new song must not inherit the old one's resume point: a recovery
    /// (or a rebuilt stream that has not rendered yet) would otherwise seek
    /// it there and start it.
    pub(crate) fn forget_resume(&mut self) {
        match &mut self.audio {
            AudioState::Recovering(r) => r.resume = Resume::STOPPED,
            AudioState::Running(a) => {
                if let Some(r) = &mut a.rebuilt {
                    r.resume = Resume::STOPPED;
                }
            }
            AudioState::Disabled | AudioState::Failed(_) => {}
        }
    }

    /// `Home` while the stream is down or has not rendered yet: the transport
    /// must resume at tick 0, not where the stream was lost.
    pub(crate) fn resume_from_start(&mut self) {
        match &mut self.audio {
            AudioState::Recovering(r) => r.resume.tick = 0,
            AudioState::Running(a) => {
                if let Some(r) = &mut a.rebuilt {
                    r.resume.tick = 0;
                }
            }
            AudioState::Disabled | AudioState::Failed(_) => {}
        }
    }

    /// Frontends call this once per frame, right after `tick`: it notices a
    /// lost stream, reopens it through `backend` with backoff and fallbacks,
    /// and resumes the transport. Does nothing without audio (`--no-audio`).
    pub fn supervise_audio(&mut self, backend: &mut dyn AudioBackend) {
        if std::mem::take(&mut self.restart_requested) {
            self.start_restart(backend);
        }
        match &self.audio {
            AudioState::Running(_) => self.supervise_running(backend),
            AudioState::Recovering(_) => self.try_recover(backend),
            AudioState::Disabled | AudioState::Failed(_) => {}
        }
    }

    pub(crate) fn request_audio_restart(&mut self) {
        if matches!(self.audio, AudioState::Disabled) {
            self.set_status("audio disabled (--no-audio)");
        } else {
            self.restart_requested = true;
        }
    }

    fn start_restart(&mut self, backend: &mut dyn AudioBackend) {
        let now_ms = self.now_ms;
        match &mut self.audio {
            AudioState::Recovering(r) => {
                r.failures = 0;
                r.next_try_ms = now_ms;
            }
            AudioState::Running(_) => self.begin_recovery(LossReason::Manual, backend),
            AudioState::Failed(_) => self.reopen_after_startup_failure(backend),
            AudioState::Disabled => {}
        }
    }

    fn reopen_after_startup_failure(&mut self, backend: &mut dyn AudioBackend) {
        match backend.open(Fallback::Requested) {
            Ok(opened) => self.attach_audio_resuming(opened, Reattach::fresh()),
            Err(e) => {
                let message = bounded(&e);
                self.set_error(format!("Audio restart failed: {message}"));
                self.audio = AudioState::Failed(message);
            }
        }
    }

    fn supervise_running(&mut self, backend: &mut dyn AudioBackend) {
        self.note_informational_error();
        if let Some(reason) = self.loss_reason() {
            self.begin_recovery(reason, backend);
            // The first attempt is immediate: the device may just be back.
            self.try_recover(backend);
        }
    }

    /// Informational codes (display only) get one status message and are cleared.
    fn note_informational_error(&mut self) {
        let AudioState::Running(a) = &self.audio else {
            return;
        };
        let shared = &a.handle.shared;
        let code = shared.stream_error();
        if code == StreamErrorCode::None || code.is_fatal() {
            return;
        }
        shared.acknowledge_stream_error(code);
        self.set_status(format!("Audio: {code:?}"));
    }

    fn loss_reason(&mut self) -> Option<LossReason> {
        let (now_ms, policy) = (self.now_ms, self.policy);
        let AudioState::Running(a) = &mut self.audio else {
            return None;
        };
        let shared = &a.handle.shared;
        let code = shared.stream_error();
        if code.is_fatal() {
            return Some(LossReason::Stream(code));
        }
        let frames = shared.frames_rendered();
        a.watchdog
            .poll(now_ms, frames, &policy)
            .then_some(LossReason::Stalled)
    }

    /// Failed attempts to carry into a recovery: a stream that a rebuild
    /// opened and that did not stay up for `stable_ms` keeps the backoff.
    fn failures_after_loss(&self, a: &Audio, reason: LossReason) -> u32 {
        let age_ms = self.now_ms.saturating_sub(a.watchdog.opened_ms());
        match a.rebuilt {
            Some(r) if reason != LossReason::Manual && age_ms < self.policy.stable_ms => {
                r.failures + 1
            }
            _ => 0,
        }
    }

    fn recovery_for(&self, a: &Audio, reason: LossReason) -> Recovery {
        let failures = self.failures_after_loss(a, reason);
        Recovery {
            reason,
            failures,
            next_try_ms: self.now_ms + RecoveryPolicy::backoff_ms(failures),
            resume: a.resume_point(self.playing),
            xruns_base: a.xruns_total(),
            last_error: None,
        }
    }

    /// Closes the dead stream on this (the UI) thread, then drops its handle
    /// by replacing the state, so the UI thread is the last owner of the
    /// garbage ring.
    fn begin_recovery(&mut self, reason: LossReason, backend: &mut dyn AudioBackend) {
        // The notes played so far are kept; playback resumes without recording.
        self.finish_take();
        let AudioState::Running(a) = &self.audio else {
            return;
        };
        let recovery = self.recovery_for(a, reason);
        self.playing = false;
        self.outbox.discard();
        backend.close();
        self.set_status(format!("Audio lost ({reason}): reconnecting"));
        self.audio = AudioState::Recovering(Box::new(recovery));
    }

    fn try_recover(&mut self, backend: &mut dyn AudioBackend) {
        let AudioState::Recovering(r) = &self.audio else {
            return;
        };
        if self.now_ms < r.next_try_ms {
            return;
        }
        let fallback = self.policy.fallback_for(r.failures);
        match backend.open(fallback) {
            Ok(opened) => {
                let reattach = r.attach(fallback);
                self.attach_audio_resuming(opened, reattach);
            }
            Err(e) => self.note_failed_attempt(&e),
        }
    }

    fn note_failed_attempt(&mut self, error: &str) {
        let now_ms = self.now_ms;
        let AudioState::Recovering(r) = &mut self.audio else {
            return;
        };
        r.failures += 1;
        r.next_try_ms = now_ms + RecoveryPolicy::backoff_ms(r.failures);
        r.last_error = Some(bounded(error));
    }

    /// Attaches a rebuilt stream and puts the transport back where it was.
    /// Auto-play only returns on the requested output (PLAN.md 2.6).
    pub(crate) fn attach_audio_resuming(&mut self, opened: OpenedAudio, re: Reattach) {
        let label = opened.label.clone();
        self.attach_audio(opened.handle, opened.label);
        if let AudioState::Running(a) = &mut self.audio {
            a.xruns_base = re.xruns_base;
            a.rebuilt = Some(Rebuilt {
                failures: re.failures,
                resume: Resume {
                    playing: re.resume.playing && re.fallback == Fallback::Requested,
                    ..re.resume
                },
            });
        }
        // The resync above carries the project's master fader.
        self.outbox.push(Command::SettleMixer);
        self.outbox
            .push(Command::Transport(TransportCmd::Seek(re.resume.tick)));
        self.loops_wrapped = 0;
        if re.resume.playing && re.fallback == Fallback::Requested {
            self.playing = true;
            self.outbox.push(Command::Transport(TransportCmd::Play));
        }
        self.say_audio_restored(&label, &re);
        self.flush();
    }

    fn say_audio_restored(&mut self, label: &str, re: &Reattach) {
        match re.fallback.describe() {
            None if re.first_start => self.set_status(format!("Audio started on {label}")),
            None => self.set_status(format!("Audio restored on {label}")),
            Some(what) => {
                // Sticky: the requested device is only retried by `:audio-restart`.
                let message = format!("Audio restored on {label} (fallback: {what}), press play");
                self.ui.status = Some((message, u64::MAX));
                self.ui.status_error = false;
            }
        }
    }
}
