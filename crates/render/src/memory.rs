//! The client's own GPU memory: the bytes its buffers and textures hold, its peak over a run,
//! and the cap the machine profile gives it (#400).
//!
//! The figure comes from wgpu's allocator report (`wgpu::Device::generate_allocator_report`, Vulkan
//! only): `total_allocated_bytes` is what the buffers and textures the client made hold, and
//! `total_reserved_bytes` is what the allocator has reserved in blocks for them. Every
//! [`crate::Offscreen`] and [`crate::Renderer`] samples it at construction and after the
//! operations that allocate (scene
//! updates, draws, rebuilds and readbacks), and the process keeps the highest figure seen over all
//! contexts of a bench run. Under [`machine::Profile::LOW_END`] (and `--profile low-end`, or
//! `--video-memory-mib N`) the profile's cap is 4 GiB; a peak over it is the named failure
//! [`cap_failure`], which the bench report lists as `gpu_memory`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The name of the failure in the bench report when the client's GPU allocations go over the cap.
pub const CAP_FAILURE: &str = "gpu_memory";

/// A peak and a cap, for tests and for the process-wide figure. The live allocations are counted
/// through wgpu's allocator report; a sample lower than the peak never lowers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryTracker {
    cap: Option<u64>,
    peak_allocated: u64,
    peak_reserved: u64,
    sampled: bool,
}

impl MemoryTracker {
    /// A tracker with a cap in bytes (`None`: no cap).
    pub fn new(cap: Option<u64>) -> Self {
        Self {
            cap,
            peak_allocated: 0,
            peak_reserved: 0,
            sampled: false,
        }
    }

    /// A sample of live allocations and reserved blocks, in bytes.
    pub fn observe(&mut self, allocated: u64, reserved: u64) {
        self.sampled = true;
        self.peak_allocated = self.peak_allocated.max(allocated);
        self.peak_reserved = self.peak_reserved.max(reserved);
    }

    pub fn cap(&self) -> Option<u64> {
        self.cap
    }

    pub fn peak_allocated(&self) -> Option<u64> {
        self.sampled.then_some(self.peak_allocated)
    }

    pub fn peak_reserved(&self) -> Option<u64> {
        self.sampled.then_some(self.peak_reserved)
    }

    /// Whether the peak live allocations went over the cap.
    pub fn over(&self) -> bool {
        self.sampled && self.cap.is_some_and(|cap| self.peak_allocated > cap)
    }

    /// The named bench failure, if the peak is over the cap.
    pub fn failure(&self) -> Option<&'static str> {
        self.over().then_some(CAP_FAILURE)
    }
}

/// The process's peak over every sampled context of a run: zero until a device reports, so an
/// adapter whose allocator cannot report has `None`.
static SAMPLED: AtomicBool = AtomicBool::new(false);
static PEAK_ALLOCATED: AtomicU64 = AtomicU64::new(0);
static PEAK_RESERVED: AtomicU64 = AtomicU64::new(0);

/// Forgets the peak, for the start of a bench run: the figure is of that run's contexts.
pub fn reset_peak() {
    PEAK_ALLOCATED.store(0, Ordering::Relaxed);
    PEAK_RESERVED.store(0, Ordering::Relaxed);
    SAMPLED.store(false, Ordering::Relaxed);
}

/// Samples `device`'s allocator and adds it to the process's peak. Returns the sample, or `None`
/// where the adapter's allocator cannot report.
pub fn sample(device: &wgpu::Device) -> Option<crate::hw::DeviceMemory> {
    let memory = crate::hw::DeviceMemory::of(device)?;
    PEAK_RESERVED.fetch_max(memory.reserved_bytes, Ordering::Relaxed);
    PEAK_ALLOCATED.fetch_max(memory.allocated_bytes, Ordering::Relaxed);
    SAMPLED.store(true, Ordering::Relaxed);
    Some(memory)
}

/// The process's peak and cap, from the machine profile.
pub fn tracker() -> MemoryTracker {
    let mut tracker = MemoryTracker::new(machine::profile().gpu_memory_cap());
    if SAMPLED.load(Ordering::Relaxed) {
        tracker.observe(
            PEAK_ALLOCATED.load(Ordering::Relaxed),
            PEAK_RESERVED.load(Ordering::Relaxed),
        );
    }
    tracker
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tracker_keeps_the_peak_and_names_a_cap_failure_only_over_the_cap() {
        let cap = 4 * machine::GIB;
        let mut tracker = MemoryTracker::new(Some(cap));
        assert_eq!(tracker.peak_allocated(), None);
        assert_eq!(tracker.failure(), None);
        tracker.observe(machine::GIB, machine::GIB + 128 * machine::MIB);
        assert!(!tracker.over());
        assert_eq!(tracker.failure(), None);
        // At the cap is not over it.
        tracker.observe(cap, cap + 64 * machine::MIB);
        assert!(!tracker.over());
        assert_eq!(tracker.failure(), None);
        // One byte over is the named failure, and a lower later sample does not clear the peak.
        tracker.observe(cap + 1, cap + 64 * machine::MIB);
        assert!(tracker.over());
        assert_eq!(tracker.failure(), Some(CAP_FAILURE));
        tracker.observe(machine::MIB, machine::MIB);
        assert_eq!(tracker.peak_allocated(), Some(cap + 1));
        assert_eq!(tracker.peak_reserved(), Some(cap + 64 * machine::MIB));
        assert_eq!(tracker.failure(), Some(CAP_FAILURE));
    }

    #[test]
    fn no_cap_or_no_sample_never_fails() {
        let mut uncapped = MemoryTracker::new(None);
        uncapped.observe(u64::MAX / 2, u64::MAX);
        assert!(!uncapped.over());
        assert_eq!(uncapped.failure(), None);
        let empty = MemoryTracker::new(Some(1));
        assert!(!empty.over());
        assert_eq!(empty.failure(), None);
    }
}
