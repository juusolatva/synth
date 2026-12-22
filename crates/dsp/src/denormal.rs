//! Flush-to-zero / denormals-are-zero guard (PLAN.md 2.6, 11.3).
//!
//! Subnormal floats are up to ~100x slower on x86. Recursive DSP (filters,
//! envelope tails, reverb feedback) produces them as signals decay, so every
//! audio callback and the offline renderer run inside an [`FtzGuard`].
//!
//! The guard saves the previous control register value and restores it on
//! drop, because the audio host owns the thread.

/// Enables FTZ and DAZ for the current thread while alive. Not `Send`: the
/// saved register value belongs to the creating thread.
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<dsp::denormal::FtzGuard>();
/// ```
#[derive(Debug)]
#[must_use = "the guard restores the previous mode when dropped"]
pub struct FtzGuard {
    #[cfg_attr(
        not(any(target_arch = "x86_64", target_arch = "aarch64")),
        allow(dead_code)
    )]
    prev: imp::Reg,
    /// Makes the guard `!Send` (and `!Sync`): the saved register belongs to
    /// the thread that created it.
    _not_send: std::marker::PhantomData<*const ()>,
}

impl FtzGuard {
    #[inline]
    pub fn new() -> Self {
        let prev = imp::read();
        imp::write(imp::enable(prev));
        Self {
            prev,
            _not_send: std::marker::PhantomData,
        }
    }
}

/// True if flush-to-zero is currently enabled on this thread (for tests and
/// diagnostics; always false on architectures without a guard).
#[must_use]
pub fn is_enabled() -> bool {
    imp::is_enabled(imp::read())
}

impl Default for FtzGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FtzGuard {
    #[inline]
    fn drop(&mut self) {
        imp::write(self.prev);
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod imp {
    use core::arch::asm;

    pub type Reg = u32;
    const FTZ: u32 = 1 << 15;
    const DAZ: u32 = 1 << 6;

    #[inline]
    pub fn read() -> Reg {
        let mut v: u32 = 0;
        // SAFETY: STMXCSR stores the 32-bit MXCSR register to a valid, aligned,
        // writable u32 on our stack. SSE is always available on x86_64.
        unsafe { asm!("stmxcsr [{}]", in(reg) &mut v, options(nostack, preserves_flags)) };
        v
    }

    #[inline]
    pub fn write(v: Reg) {
        // SAFETY: LDMXCSR loads MXCSR from a valid u32. Callers only pass values
        // read from MXCSR with FTZ/DAZ bits changed, so no reserved bit is set.
        unsafe { asm!("ldmxcsr [{}]", in(reg) &v, options(nostack, preserves_flags, readonly)) };
    }

    #[inline]
    pub fn enable(v: Reg) -> Reg {
        v | FTZ | DAZ
    }

    pub fn is_enabled(v: Reg) -> bool {
        v & (FTZ | DAZ) == FTZ | DAZ
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(unsafe_code)]
mod imp {
    use core::arch::asm;

    pub type Reg = u64;
    /// FPCR.FZ flushes both inputs and outputs on AArch64.
    const FZ: u64 = 1 << 24;

    #[inline]
    pub fn read() -> Reg {
        let v: u64;
        // SAFETY: reading FPCR has no side effects and is allowed at EL0.
        unsafe { asm!("mrs {}, fpcr", out(reg) v, options(nomem, nostack, preserves_flags)) };
        v
    }

    #[inline]
    pub fn write(v: Reg) {
        // SAFETY: writing FPCR is allowed at EL0; we only toggle the FZ bit of a
        // value previously read from FPCR.
        unsafe { asm!("msr fpcr, {}", in(reg) v, options(nomem, nostack, preserves_flags)) };
    }

    #[inline]
    pub fn enable(v: Reg) -> Reg {
        v | FZ
    }

    pub fn is_enabled(v: Reg) -> bool {
        v & FZ != 0
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod imp {
    pub type Reg = ();
    pub fn read() -> Reg {}
    pub fn write(_: Reg) {}
    pub fn enable(_: Reg) -> Reg {}
    pub fn is_enabled(_: Reg) -> bool {
        false
    }
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;
    use std::hint::black_box;

    fn subnormal_product() -> f32 {
        black_box(f32::MIN_POSITIVE / 4.0) * black_box(1.0)
    }

    #[test]
    fn flushes_inside_and_restores_after() {
        assert_ne!(subnormal_product(), 0.0, "subnormals work before the guard");
        assert!(!is_enabled());
        {
            let _g = FtzGuard::new();
            assert!(is_enabled());
            assert_eq!(subnormal_product(), 0.0);
            // DAZ: a subnormal *input* compares equal to zero.
            assert!(
                black_box(f32::MIN_POSITIVE / 4.0) == black_box(0.0),
                "denormal inputs are zero"
            );
            {
                let _nested = FtzGuard::new();
                assert_eq!(subnormal_product(), 0.0);
            }
            assert_eq!(
                subnormal_product(),
                0.0,
                "inner drop restores the outer (flushing) mode"
            );
        }
        assert_ne!(
            subnormal_product(),
            0.0,
            "the previous mode is restored on drop"
        );
        assert!(!is_enabled());
    }
}
