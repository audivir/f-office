//! The bounds of a macro's run.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The largest file that the engine takes, in bytes.
pub const MAX_INPUT_BYTES: usize = 64 << 20;

/// The memory that the engine may have for each byte of its input. The engine holds the file, a
/// copy of it and the room of a growing buffer: a file of 20 MiB took 62 MiB.
const MEMORY_PER_INPUT_BYTE: usize = 3;

/// The bounds of an inspection and of each run.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The memory of the engine in bytes, beside three bytes for each byte of the file.
    pub memory_bytes: usize,
    /// The time that the engine computes in one call. The time of the host, such as an open
    /// dialog, does not count.
    pub engine_time: Duration,
    /// The bytes of VBA source.
    pub source_bytes: u64,
    /// The instructions of VBA in one run.
    pub instructions: u64,
    /// The bytes that `Debug.Print` writes in one run.
    pub output_bytes: u64,
    /// The nested calls of procedures.
    pub call_frames: u64,
    /// The requests to the host in one run.
    pub host_requests: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 32 << 20,
            engine_time: Duration::from_secs(30),
            source_bytes: 1 << 20,
            instructions: 1_000_000,
            output_bytes: 64 << 10,
            call_frames: 256,
            host_requests: 50_000,
        }
    }
}

impl Limits {
    /// The memory of an engine that gets `input` bytes.
    pub(crate) const fn memory_for(&self, input: usize) -> usize {
        self.memory_bytes
            .saturating_add(input.saturating_mul(MEMORY_PER_INPUT_BYTE))
    }
}

/// A switch that stops a run from another thread or from the host. A clone is the same switch.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Stops the run, now and for good.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
