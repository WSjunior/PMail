//! Left clicks on the icon: the first opens PMail, and the clicks that follow within a second (a double click's second
//! one) do not open it again.

use std::time::Duration;

/// Clicks this soon after the one that opened PMail do nothing.
pub const QUIET: Duration = Duration::from_secs(1);

/// Accepts a click and refuses those that follow until [`QUIET`] has passed. Times are measured from one fixed
/// instant the caller keeps.
#[derive(Debug, Default)]
pub struct Clicks {
    last: Option<Duration>,
}

impl Clicks {
    /// Whether the click at `now` opens PMail; when it does, it becomes the last one.
    pub fn pass(&mut self, now: Duration) -> bool {
        if self.last.is_some_and(|last| now.saturating_sub(last) < QUIET) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn the_first_click_opens() {
        assert!(Clicks::default().pass(ms(5_000)));
    }

    #[test]
    fn a_double_click_opens_once() {
        let mut clicks = Clicks::default();
        assert!(clicks.pass(ms(5_000)));
        assert!(!clicks.pass(ms(5_300)));
    }

    #[test]
    fn a_click_after_the_quiet_time_opens_again() {
        let mut clicks = Clicks::default();
        assert!(clicks.pass(ms(5_000)));
        assert!(!clicks.pass(ms(5_999)));
        assert!(clicks.pass(ms(6_000)));
        assert!(!clicks.pass(ms(6_400)));
    }
}
