//! How long to wait for a lock of another connection.

use std::thread::sleep;
use std::time::{Duration, Instant};

/// Milliseconds to sleep after each failed try. The last one repeats.
const DELAYS_MS: [u64; 7] = [1, 2, 5, 10, 15, 20, LONGEST_DELAY_MS];
const LONGEST_DELAY_MS: u64 = 25;

/// Waits for one lock at a time, like SQLite's own busy timeout.
#[derive(Debug)]
pub(crate) struct LockWait {
    timeout: Duration,
    started: Instant,
}

impl LockWait {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            started: Instant::now(),
        }
    }

    /// Sleeps until the next try. `tries` counts the earlier calls for the same lock. Returns false,
    /// without sleeping, once the timeout has passed.
    pub(crate) fn sleep_before_retry(&mut self, tries: i32) -> bool {
        if tries == 0 {
            self.started = Instant::now();
        }
        let left = self.timeout.saturating_sub(self.started.elapsed());
        if left.is_zero() {
            return false;
        }
        let delay = usize::try_from(tries)
            .ok()
            .and_then(|tries| DELAYS_MS.get(tries))
            .copied()
            .unwrap_or(LONGEST_DELAY_MS);
        sleep(Duration::from_millis(delay).min(left));
        true
    }
}
