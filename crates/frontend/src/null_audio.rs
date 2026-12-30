//! A scripted fake audio device for `scripts/smoke-tui.py --unplug`.
//!
//! Compiled in debug builds only and selected by `SYNTH_SMOKE_AUDIO_LOSS_MS`,
//! like `SYNTH_SMOKE_PANIC`. It plays the whole "unplug and recover" story
//! through the real `run` loop without hardware:
//!
//! 1. open #1 succeeds; after the configured delay the stream "dies"
//!    (a fatal `DeviceNotAvailable` is raised and processing stops);
//! 2. opens #2 to #4 fail ("simulated: device not found");
//! 3. open #5 succeeds and that stream never fails again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use app_core::{AudioBackend, Fallback, OpenedAudio};
use engine::{Engine, EngineConfig, EngineShared, StreamErrorCode};

const SAMPLE_RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 64;
/// The open number that succeeds again after the failures.
const RECOVERY_OPEN: u32 = 5;
/// Opens that fail, counted from the second.
const FAILING_OPENS: std::ops::Range<u32> = 2..RECOVERY_OPEN;

/// The environment variable that turns the null backend on; its value is the
/// delay in milliseconds before the first stream is lost.
pub const ENV: &str = "SYNTH_SMOKE_AUDIO_LOSS_MS";

/// The loss delay from the environment, if set and a number.
pub fn loss_delay_from_env() -> Option<Duration> {
    let ms = std::env::var(ENV).ok()?.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(ms))
}

/// The thread that stands in for the audio callback.
struct Pacer {
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

impl Pacer {
    /// Renders blocks at real-time pace; with `lose_after` set, the stream
    /// dies after that long: the error is raised and nothing more is rendered.
    fn spawn(mut engine: Engine, shared: Arc<EngineShared>, lose_after: Option<Duration>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let join = std::thread::spawn(move || {
            let block = Duration::from_secs_f64(BLOCK_FRAMES as f64 / f64::from(SAMPLE_RATE));
            let start = Instant::now();
            let mut out = [0.0f32; BLOCK_FRAMES * 2];
            let mut next = start;
            while !flag.load(Ordering::Acquire) {
                if lose_after.is_some_and(|d| start.elapsed() >= d) {
                    shared.set_stream_error(StreamErrorCode::DeviceNotAvailable);
                    park_until(&flag);
                    break;
                }
                engine.process(&mut out);
                next += block;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        Self { stop, join }
    }

    /// Stops the thread and waits for it; the engine is dropped with it.
    fn stop(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.join.join();
    }
}

fn park_until(flag: &AtomicBool) {
    while !flag.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The scripted backend (see the module comment).
pub struct NullBackend {
    loss_after: Duration,
    opens: u32,
    pacer: Option<Pacer>,
}

impl NullBackend {
    pub fn new(loss_after: Duration) -> Self {
        Self {
            loss_after,
            opens: 0,
            pacer: None,
        }
    }
}

impl AudioBackend for NullBackend {
    fn open(&mut self, _fallback: Fallback) -> Result<OpenedAudio, String> {
        debug_assert!(self.pacer.is_none(), "open before close");
        self.opens += 1;
        if FAILING_OPENS.contains(&self.opens) {
            return Err("simulated: device not found".into());
        }
        let (engine, handle) = Engine::bare(EngineConfig {
            sample_rate: SAMPLE_RATE,
        });
        let lose_after = (self.opens == 1).then_some(self.loss_after);
        self.pacer = Some(Pacer::spawn(engine, Arc::clone(&handle.shared), lose_after));
        Ok(OpenedAudio {
            handle,
            label: format!("null device (open #{})", self.opens),
        })
    }

    fn close(&mut self) {
        if let Some(pacer) = self.pacer.take() {
            pacer.stop();
        }
    }
}

impl Drop for NullBackend {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_fails_three_opens_then_recovers() {
        let mut b = NullBackend::new(Duration::from_secs(3600));
        let first = b.open(Fallback::Requested);
        assert!(first.is_ok());
        b.close();
        let results: Vec<bool> = (0..4)
            .map(|_| {
                let r = b.open(Fallback::Requested);
                b.close();
                r.is_ok()
            })
            .collect();
        assert_eq!(results, [false, false, false, true]);
    }

    #[test]
    fn the_first_stream_dies_after_the_delay() {
        let mut b = NullBackend::new(Duration::from_millis(20));
        let opened = b.open(Fallback::Requested).expect("open #1");
        let deadline = Instant::now() + Duration::from_secs(5);
        while opened.handle.shared.stream_error() == StreamErrorCode::None
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            opened.handle.shared.stream_error(),
            StreamErrorCode::DeviceNotAvailable
        );
        b.close();
    }

    #[test]
    fn close_is_idempotent() {
        let mut b = NullBackend::new(Duration::from_secs(1));
        b.close();
        b.close();
    }
}
