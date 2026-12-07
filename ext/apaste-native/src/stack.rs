//! Paste Stack FIFO queue state management.

use std::collections::VecDeque;

/// Maintains an ordered FIFO queue of clip IDs for sequential pasting.
#[derive(Debug, Default)]
pub struct PasteStack {
    enabled: bool,
    queue: VecDeque<String>,
}

impl PasteStack {
    /// Creates a new disabled, empty Paste Stack.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether Paste Stack auto-capture mode is currently enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Enables or disables Paste Stack collection mode.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Appends a clip ID to the back of the FIFO queue.
    pub fn push(&mut self, item_id: impl Into<String>) {
        self.queue.push_back(item_id.into());
    }

    /// Pops and returns the oldest clip ID from the front of the queue.
    pub fn pop_front(&mut self) -> Option<String> {
        self.queue.pop_front()
    }

    /// Removes all queued occurrences of `item_id` and returns `true` if any existed.
    pub fn remove(&mut self, item_id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|id| id != item_id);
        self.queue.len() != before
    }

    /// Removes all queued clip IDs without changing `enabled`.
    pub fn clear(&mut self) {
        self.queue.clear();
    }

    /// Returns the queued clip IDs in FIFO order (front to back).
    #[must_use]
    pub fn item_ids(&self) -> Vec<String> {
        self.queue.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_stack_fifo_operations() {
        let mut stack = PasteStack::new();
        assert!(!stack.is_enabled());
        assert!(stack.item_ids().is_empty());

        stack.set_enabled(true);
        assert!(stack.is_enabled());

        stack.push("clip-1");
        stack.push("clip-2");
        stack.push("clip-3");
        assert_eq!(stack.item_ids(), vec!["clip-1", "clip-2", "clip-3"]);
        assert_eq!(stack.item_ids().len(), 3);

        assert!(stack.remove("clip-2"));
        assert!(!stack.remove("missing"));
        assert_eq!(stack.item_ids(), vec!["clip-1", "clip-3"]);

        assert_eq!(stack.pop_front().as_deref(), Some("clip-1"));
        assert_eq!(stack.pop_front().as_deref(), Some("clip-3"));
        assert_eq!(stack.pop_front(), None);
        assert!(stack.item_ids().is_empty());

        stack.push("clip-4");
        stack.clear();
        assert!(stack.item_ids().is_empty());
        assert!(stack.is_enabled());
    }
}
