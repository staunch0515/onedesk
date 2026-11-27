//! The time budget of one plugin invocation while it waits: for the user, or for a transfer or an
//! outside program. Waiting pauses the budget (within limits) instead of spending it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Time an invocation spends waiting (D345, D349, D355, D361): it does not count against the
/// invocation's time budget, but does not reset it either — the deadline moves by exactly the
/// time spent waiting. Two kinds of waits:
/// - for the user (`enter`): no limit;
/// - for `transfer.*` / `process.run` (`enter_wait`): at most `cap` in total per invocation
///   (D361, review #2: overlapping calls would otherwise pause the budget for ever). Overlapping
///   calls count once; time already paused for the user is not counted again.
#[derive(Debug)]
pub struct Hold {
    st: Mutex<HoldState>,
}

#[derive(Debug)]
struct HoldState {
    user: usize,
    wait: usize,
    /// Paused for the user / for transfers and programs, up to `since`.
    user_paused: Duration,
    wait_paused: Duration,
    since: Instant,
    cap: Duration,
}

/// D361: the most an invocation's budget is paused for `transfer.*` / `process.run`.
pub const MAX_WAIT_PAUSE: Duration = Duration::from_secs(3600);

impl Default for Hold {
    fn default() -> Self {
        Hold {
            st: Mutex::new(HoldState {
                user: 0,
                wait: 0,
                user_paused: Duration::ZERO,
                wait_paused: Duration::ZERO,
                since: Instant::now(),
                cap: MAX_WAIT_PAUSE,
            }),
        }
    }
}

impl HoldState {
    /// Books the time since the last change to the kind of pause in force (user first).
    fn settle(&mut self) {
        let now = Instant::now();
        let dt = now - self.since;
        if self.user > 0 {
            self.user_paused += dt;
        } else if self.wait > 0 {
            self.wait_paused += dt;
        }
        self.since = now;
    }
}

pub struct HoldGuard(Arc<Hold>, bool);

impl Hold {
    /// Waiting for the user.
    pub fn enter(self: &Arc<Self>) -> HoldGuard {
        let mut st = self.st.lock().unwrap();
        st.settle();
        st.user += 1;
        HoldGuard(self.clone(), true)
    }

    /// Waiting for a transfer or a program (counts against the cap).
    pub fn enter_wait(self: &Arc<Self>) -> HoldGuard {
        let mut st = self.st.lock().unwrap();
        st.settle();
        st.wait += 1;
        HoldGuard(self.clone(), false)
    }

    /// The most the budget is paused for transfers and programs (tests set it lower).
    pub fn set_cap(&self, cap: Duration) {
        self.st.lock().unwrap().cap = cap;
    }

    pub fn held(&self) -> bool {
        let mut st = self.st.lock().unwrap();
        st.settle();
        st.user > 0 || (st.wait > 0 && st.wait_paused < st.cap)
    }

    /// When the budget of an invocation that started at `start` ends (while not held):
    /// start + budget + the time spent waiting (for transfers and programs: at most the cap).
    pub fn deadline(&self, start: Instant, budget: Duration) -> Instant {
        let mut st = self.st.lock().unwrap();
        st.settle();
        start + budget + st.user_paused + st.wait_paused.min(st.cap)
    }
}

impl Drop for HoldGuard {
    fn drop(&mut self) {
        let mut st = self.0.st.lock().unwrap();
        st.settle();
        if self.1 {
            st.user -= 1;
        } else {
            st.wait -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_programs_count_once_and_at_most_the_cap() {
        let h = Arc::new(Hold::default());
        h.set_cap(Duration::from_millis(150));
        let start = Instant::now();
        let budget = Duration::from_secs(10);
        {
            // Two overlapping waits: paused once, and only up to the cap.
            let _a = h.enter_wait();
            let _b = h.enter_wait();
            std::thread::sleep(Duration::from_millis(100));
            assert!(h.held());
            std::thread::sleep(Duration::from_millis(100));
            assert!(!h.held(), "over the cap: the budget runs again");
        }
        let d = h.deadline(start, budget) - start;
        assert!(d >= budget + Duration::from_millis(150) && d < budget + Duration::from_millis(160), "{d:?}");
        // Waiting for the user has no cap.
        {
            let _u = h.enter();
            let _w = h.enter_wait();
            std::thread::sleep(Duration::from_millis(60));
            assert!(h.held());
        }
        let d2 = h.deadline(start, budget) - start;
        assert!(d2 >= d + Duration::from_millis(60), "{d2:?}");
        assert!(!h.held());
    }
}
