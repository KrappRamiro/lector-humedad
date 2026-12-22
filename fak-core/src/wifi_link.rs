//! Decides what to do when the WiFi link drops.
//!
//! The router can go off at any time, and nobody is there to restart the device.
//! Something has to notice the drop, try to reconnect, and give up after a while.
//! This module is the deciding part of that job. It does no I/O and never reads a clock.
//!
//! The caller checks the link on a timer and passes the result to [`WifiLinkMonitor::step`], with the current time since boot.
//! `step` answers with an [`Action`], and the caller carries it out: log, reconnect or restart.
//! The monitor only remembers when the link first went down.
//! Because it takes the time as an argument, a host test can check every case without waiting.
//!
//! ```
//! use core::time::Duration;
//! use fak_core::wifi_link::{Action, WifiLinkMonitor};
//!
//! let mut monitor = WifiLinkMonitor::default();
//! let at = Duration::from_secs;
//!
//! // The link is up and was up: nothing to do.
//! assert_eq!(monitor.step(true, at(0)), Action::Wait);
//! // The first check that finds it down: start reconnecting.
//! assert_eq!(monitor.step(false, at(10)), Action::Reconnect);
//! // Still down, within the limit: try again.
//! assert_eq!(monitor.step(false, at(15)), Action::Retry);
//! // It came back: the caller logs it, and the monitor forgets the drop.
//! assert_eq!(monitor.step(true, at(20)), Action::Recovered);
//! ```
//!
//! `fak-esp` uses it in `wifi::monitor`.

use core::time::Duration;

/// How long the link may stay down before the board restarts.
// TODO: Hardcoding this in the library seems like a bad idea. Will fix later.
pub const DOWN_LIMIT: Duration = Duration::from_mins(3);

/// What the caller should do after one check of the link.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// The link is up and was already up: nothing to do
    Wait,
    /// First check of a drop: log a warning and start reconnecting
    Reconnect,
    /// Still down, we are still within `DOWN_LIMIT`
    Retry,
    /// The link came back after a drop, should log it.
    Recovered,
    /// Down for `DOWN_LIMIT` or longer, should restart the board
    Restart,
}

/// Remembers, between checks, when the WiFi link went down.
/// Make one with `default()` and call [`step`](Self::step) on every check.
#[derive(Debug, Default)]
pub struct WifiLinkMonitor {
    /// Time since boot of the first check that found the link down,
    /// or `None` while the link is up
    down_since: Option<Duration>,
}

impl WifiLinkMonitor {
    /// Decides what to do after one check of the link.
    /// `is_up` is what the check found, and `now` is the time since boot.
    /// A reading error counts as down.
    /// Pass a `now` that never goes back, such as the time since boot.
    pub fn step(&mut self, is_up: bool, now: Duration) -> Action {
        // my good friend claude made this table for me:
        // ┌───────┬───────────────────────────────┬───────────┬──────────────────┐
        // │ is_up │       down_since before       │  Result   │ down_since after │
        // ├───────┼───────────────────────────────┼───────────┼──────────────────┤
        // │ true  │ None                          │ Wait      │ None             │
        // ├───────┼───────────────────────────────┼───────────┼──────────────────┤
        // │ true  │ Some(_)                       │ Recovered │ None             │
        // ├───────┼───────────────────────────────┼───────────┼──────────────────┤
        // │ false │ None                          │ Reconnect │ Some(now)        │
        // ├───────┼───────────────────────────────┼───────────┼──────────────────┤
        // │ false │ Some(t), elapsed < DOWN_LIMIT │ Retry     │ unchanged        │
        // ├───────┼───────────────────────────────┼───────────┼──────────────────┤
        // │ false │ Some(t), elapsed ≥ DOWN_LIMIT │ Restart   │ unchanged        │
        // └───────┴───────────────────────────────┴───────────┴──────────────────┘
        match (is_up, self.down_since) {
            (true, None) => Action::Wait,
            (true, Some(_)) => {
                self.down_since = None;
                Action::Recovered
            }
            (false, None) => {
                self.down_since = Some(now);
                Action::Reconnect
            }
            (false, Some(since)) => {
                if now.saturating_sub(since) < DOWN_LIMIT {
                    Action::Retry
                } else {
                    Action::Restart
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time `n` seconds after boot.
    fn to_secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn up_without_a_drop_waits() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(true, to_secs(0)), Action::Wait);
    }

    #[test]
    fn first_down_check_reconnects() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
    }

    #[test]
    fn second_down_check_retries() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        assert_eq!(monitor.step(false, to_secs(15)), Action::Retry);
    }

    #[test]
    fn down_just_under_the_limit_retries() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        let just_under = (to_secs(10) + DOWN_LIMIT)
            .checked_sub(Duration::from_millis(1))
            .unwrap();
        assert_eq!(monitor.step(false, just_under), Action::Retry);
    }

    #[test]
    fn down_at_the_limit_restarts() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        assert_eq!(
            monitor.step(false, to_secs(10) + DOWN_LIMIT),
            Action::Restart
        );
    }

    #[test]
    fn recovery_is_reported_once() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        assert_eq!(monitor.step(true, to_secs(20)), Action::Recovered);
        assert_eq!(monitor.step(true, to_secs(25)), Action::Wait);
    }

    #[test]
    fn drop_after_recovery_reconnects_and_restarts_the_timer() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        assert_eq!(monitor.step(true, to_secs(20)), Action::Recovered);
        assert_eq!(monitor.step(false, to_secs(30)), Action::Reconnect);
        let just_under = (to_secs(30) + DOWN_LIMIT)
            .checked_sub(Duration::from_millis(1))
            .unwrap();
        assert_eq!(monitor.step(false, just_under), Action::Retry);
    }

    #[test]
    fn clock_going_backwards_does_not_panic() {
        let mut monitor = WifiLinkMonitor::default();
        assert_eq!(monitor.step(false, to_secs(10)), Action::Reconnect);
        assert_eq!(monitor.step(false, to_secs(5)), Action::Retry);
    }
}
