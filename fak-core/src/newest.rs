//! A queue that keeps only the newest item of each name.
//!
//! The firmware keeps the commands that wait to run in it.
//! A full queue that drops what arrives last would lose the final `off` of a burst, and the pump would stay on.
//! Here a newer command takes the place of the one before it, so the last one always runs.
//!
//! ```
//! use fak_core::newest::NewestByName;
//!
//! let mut commands = NewestByName::new();
//! assert_eq!(commands.put("pump", "on"), None);
//! assert_eq!(commands.put("light", "on"), None);
//! // The older command for the pump comes back, so its sender can get an answer.
//! assert_eq!(commands.put("pump", "off"), Some("on"));
//!
//! assert_eq!(commands.take(), Some(("light", "on")));
//! assert_eq!(commands.take(), Some(("pump", "off")));
//! assert_eq!(commands.take(), None);
//! ```

use std::collections::VecDeque;

/// The items that wait, at most one for each name, in the order they arrived.
#[derive(Debug)]
pub struct NewestByName<T> {
    waiting: VecDeque<(&'static str, T)>,
}

impl<T> NewestByName<T> {
    /// An empty queue.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            waiting: VecDeque::new(),
        }
    }

    /// Adds `item` at the end, and returns the item of the same name that it replaces.
    pub fn put(&mut self, name: &'static str, item: T) -> Option<T> {
        let replaced = self
            .waiting
            .iter()
            .position(|(waiting, _)| *waiting == name)
            .and_then(|position| self.waiting.remove(position));
        self.waiting.push_back((name, item));
        replaced.map(|(_, item)| item)
    }

    /// Takes the item that has waited the longest, with its name.
    pub fn take(&mut self) -> Option<(&'static str, T)> {
        self.waiting.pop_front()
    }
}

impl<T> Default for NewestByName<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_ends_in_its_last_item() {
        let mut queue = NewestByName::new();
        let replaced: Vec<u32> = (1..=100)
            .filter_map(|number| queue.put("pump", number))
            .collect();
        assert_eq!(replaced, (1..=99).collect::<Vec<_>>());
        assert_eq!(queue.take(), Some(("pump", 100)));
        assert_eq!(queue.take(), None);
    }

    #[test]
    fn names_do_not_replace_each_other() {
        let mut queue = NewestByName::default();
        assert_eq!(queue.put("pump", 1), None);
        assert_eq!(queue.put("light", 2), None);
        assert_eq!(queue.take(), Some(("pump", 1)));
        assert_eq!(queue.take(), Some(("light", 2)));
    }

    #[test]
    fn a_taken_item_is_not_replaced() {
        let mut queue = NewestByName::new();
        assert_eq!(queue.put("pump", 1), None);
        assert_eq!(queue.take(), Some(("pump", 1)));
        assert_eq!(queue.put("pump", 2), None);
    }
}
