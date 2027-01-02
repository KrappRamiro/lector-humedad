//! How often a device publishes its readings, and how long the broker keeps them.

/// How often a device publishes, in whole seconds and never zero.
///
/// A zero interval makes the ticker fire on every poll and floods the readings queue.
/// [`PublishInterval::from_secs`] is a `const fn`, so a zero interval in a `const` fails the build.
///
/// ```
/// use fak_core::interval::PublishInterval;
///
/// const EVERY_MINUTE: PublishInterval = match PublishInterval::from_secs(60) {
///     Some(interval) => interval,
///     None => panic!("the publish interval must be above zero"),
/// };
/// assert_eq!(EVERY_MINUTE.expiry_s(), 180);
/// assert!(PublishInterval::from_secs(0).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishInterval {
    secs: u32,
}

impl PublishInterval {
    /// Returns `None` if `secs` is zero.
    #[must_use]
    pub const fn from_secs(secs: u32) -> Option<Self> {
        if secs == 0 {
            return None;
        }
        Some(Self { secs })
    }

    /// The interval in seconds.
    #[must_use]
    pub const fn secs(self) -> u32 {
        self.secs
    }

    /// How long the broker keeps a reading, in seconds: three intervals, so it survives two that were lost.
    #[must_use]
    pub const fn expiry_s(self) -> u32 {
        self.secs.saturating_mul(3)
    }
}
