use std::collections::{HashSet, VecDeque};

/// In-memory FIFO sequential Paste Stack.
#[derive(Debug, Default)]
pub struct PasteStack {
    enabled: bool,
    queue: VecDeque<String>,
}

impl PasteStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn push(&mut self, item_id: String) {
        self.queue.push_back(item_id);
    }

    pub fn pop_front(&mut self) -> Option<String> {
        self.queue.pop_front()
    }

    pub fn remove_all(&mut self, item_id: &str) {
        self.queue.retain(|id| id != item_id);
    }

    pub fn remove_at(&mut self, index: usize) -> bool {
        self.queue.remove(index).is_some()
    }

    pub fn retain_existing(&mut self, existing: &HashSet<String>) {
        self.queue.retain(|id| existing.contains(id));
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }

    pub fn item_ids(&self) -> Vec<String> {
        self.queue.iter().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_order_and_removal() {
        let mut stack = PasteStack::new();
        assert!(!stack.is_enabled());
        stack.set_enabled(true);
        stack.push("a".into());
        stack.push("b".into());
        stack.push("a".into());
        assert_eq!(stack.len(), 3);
        assert_eq!(stack.pop_front().as_deref(), Some("a"));
        stack.remove_all("a");
        assert_eq!(stack.item_ids(), vec!["b".to_owned()]);
        stack.clear();
        assert!(stack.is_empty());
        assert!(stack.is_enabled());
    }

    #[test]
    fn remove_at_removes_only_targeted_duplicate_slot() {
        let mut stack = PasteStack::new();
        stack.push("a".into());
        stack.push("b".into());
        stack.push("a".into());
        assert!(stack.remove_at(2));
        assert_eq!(stack.item_ids(), vec!["a".to_owned(), "b".to_owned()]);
        assert!(!stack.remove_at(99));
    }
}
