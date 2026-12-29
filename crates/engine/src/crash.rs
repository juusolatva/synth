//! The crash cymbal's buffers (PLAN.md 3.3). A hit only adds up buffers that
//! were calculated beforehand: three strengths in three variations per sample
//! rate, shared by every crash of that rate.
//!
//! The audio thread only reads a slot ([`OnceLock::get`], which never blocks).
//! Everything else here allocates, locks or takes long and is for other
//! threads.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;

use dsp::crash::{Cymbal, SAMPLE_RATE, Strength, Variation};
use dsp::denormal::FtzGuard;
use dsp::resample::{Rates, resample};
use project::model::Project;
use project::patch::PatchSpec;

/// The buffers of one bank, numbered in the order they are filled: every
/// strength of the first variation, then of the others.
pub const SLOTS: usize = Strength::ALL.len() * Variation::COUNT;

/// Where the buffer of a strength and variation is.
pub(crate) fn slot_of(strength: Strength, variation: Variation) -> usize {
    let strength = match strength {
        Strength::Hard => 0,
        Strength::Medium => 1,
        Strength::Soft => 2,
    };
    variation.index() * Strength::ALL.len() + strength
}

/// The crash buffers of one sample rate, empty until filled.
pub struct CrashBank {
    rate: u32,
    cymbal: OnceLock<Cymbal>,
    slots: [OnceLock<Box<[[f32; 2]]>>; SLOTS],
    /// A worker thread is filling the slots.
    filling: AtomicBool,
}

impl fmt::Debug for CrashBank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CrashBank")
            .field("rate", &self.rate)
            .field("ready", &self.ready())
            .finish_non_exhaustive()
    }
}

impl CrashBank {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            cymbal: OnceLock::new(),
            slots: std::array::from_fn(|_| OnceLock::new()),
            filling: AtomicBool::new(false),
        }
    }

    /// The sample rate of the buffers.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// How many of the [`SLOTS`] buffers are there.
    #[must_use]
    pub fn ready(&self) -> usize {
        self.slots.iter().filter(|s| s.get().is_some()).count()
    }

    /// Calculates buffer `n` of [`SLOTS`], unless it is there, and waits for it
    /// if another thread is at it. Filling slot by slot lets the caller stop in
    /// between. Takes a while: never call it on the audio thread.
    pub fn fill(&self, n: usize) {
        if let Some(slot) = self.slots.get(n) {
            slot.get_or_init(|| self.calculate(n));
        }
    }

    fn calculate(&self, n: usize) -> Box<[[f32; 2]]> {
        let _ftz = FtzGuard::new();
        let strength = Strength::ALL[n % Strength::ALL.len()];
        let variation = Variation::new(n / Strength::ALL.len());
        let hit = self.cymbal.get_or_init(Cymbal::new);
        let rates = Rates {
            from_hz: SAMPLE_RATE,
            to_hz: self.rate,
        };
        resample(hit.hit(strength, variation), rates).into_boxed_slice()
    }

    /// Buffer `n`, if it is ready. Safe on the audio thread.
    #[inline]
    pub(crate) fn slot(&self, n: usize) -> Option<&[[f32; 2]]> {
        self.slots.get(n)?.get().map(|b| &**b)
    }
}

/// A bank of its own for tests, which no other test can fill.
#[cfg(test)]
impl CrashBank {
    pub(crate) fn private(rate: u32) -> Arc<Self> {
        Arc::new(Self::new(rate))
    }

    /// Puts `buffer` into slot `n` in place of a calculated one.
    pub(crate) fn put(&self, n: usize, buffer: Vec<[f32; 2]>) {
        let _ = self.slots[n].set(buffer.into_boxed_slice());
    }
}

/// The banks in use, one per rate, and the one kept for live playing.
struct Registry {
    /// Beside each bank its rate, so that a lookup holds no other bank, not
    /// even for a moment.
    banks: Vec<(u32, Weak<CrashBank>)>,
    live: Option<Arc<CrashBank>>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    banks: Vec::new(),
    live: None,
});

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The bank of `rate`, shared with whoever else holds it. It is made empty if
/// there is none, and freed with its last holder. Not for the audio thread.
#[must_use]
pub fn bank(rate: u32) -> Arc<CrashBank> {
    let mut registry = registry();
    registry.banks.retain(|(_, b)| b.strong_count() > 0);
    let mut of_rate = registry.banks.iter().filter(|(r, _)| *r == rate);
    if let Some(bank) = of_rate.find_map(|(_, b)| b.upgrade()) {
        return bank;
    }
    let bank = Arc::new(CrashBank::new(rate));
    registry.banks.push((rate, Arc::downgrade(&bank)));
    bank
}

/// Gets the live bank of `rate` ready without waiting: it is kept, in place of
/// the one of an earlier rate, so that it outlives a device rebuild, and one
/// thread fills it. Call whenever a song may play a crash.
pub fn prepare(rate: u32) {
    let bank = bank(rate);
    let old = registry().live.replace(Arc::clone(&bank));
    // Freed here, outside the lock, if this was its last holder.
    drop(old);
    start_worker(&bank);
}

/// Fills the bank of `rate` on this thread, for an export or a test. The
/// caller holds it for as long as its engine lives.
#[must_use]
pub fn prepare_blocking(rate: u32) -> Arc<CrashBank> {
    let bank = bank(rate);
    (0..SLOTS).for_each(|n| bank.fill(n));
    bank
}

/// Whether `project` can play a crash, and so needs a bank.
#[must_use]
pub fn needed(project: &Project) -> bool {
    project.patches.iter().any(PatchSpec::uses_crash)
}

fn start_worker(bank: &Arc<CrashBank>) {
    if bank.ready() == SLOTS || bank.filling.swap(true, Ordering::AcqRel) {
        return;
    }
    let weak = Arc::downgrade(bank);
    let spawned = thread::Builder::new()
        .name("crash".to_owned())
        .spawn(move || fill_all(&weak));
    // Without a thread the next call tries again.
    if spawned.is_err() {
        bank.filling.store(false, Ordering::Release);
    }
}

/// The worker. It holds the bank for one slot at a time, so a bank that is
/// replaced and unused stops it.
fn fill_all(bank: &Weak<CrashBank>) {
    let _ftz = FtzGuard::new();
    for n in 0..SLOTS {
        let Some(bank) = bank.upgrade() else {
            return;
        };
        bank.fill(n);
    }
    if let Some(bank) = bank.upgrade() {
        bank.filling.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
