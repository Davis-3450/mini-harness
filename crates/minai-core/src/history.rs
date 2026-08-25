//! Conversation history: byte-budgeted buffer.
//! Leading System messages are pinned (never evicted).
//! The newest message is never dropped even if it alone exceeds the budget.

use crate::types::Message;

pub struct History {
    msgs: Vec<Message>,
    budget_bytes: usize,
    approx_bytes: usize,
    /// Number of pinned system messages at the start.
    pinned: usize,
}

impl History {
    pub fn new(budget_bytes: usize) -> Self {
        Self { msgs: Vec::new(), budget_bytes, approx_bytes: 0, pinned: 0 }
    }

    pub fn budget(&self) -> usize {
        self.budget_bytes
    }

    pub fn set_budget(&mut self, budget_bytes: usize) {
        self.budget_bytes = budget_bytes;
        self.trim();
    }

    pub fn push(&mut self, msg: Message) {
        let sz = msg.approx_len();
        let is_system = matches!(msg.role, crate::types::Role::System);
        if is_system && self.msgs.iter().all(|m| !matches!(m.role, crate::types::Role::System)) {
            self.pinned = 1;
            self.msgs.insert(0, msg);
        } else if is_system {
            // later systems are not pinned; treat them as normal
            self.msgs.push(msg);
        } else {
            self.msgs.push(msg);
        }
        self.approx_bytes += sz;
        self.trim();
    }

    fn trim(&mut self) {
        while self.approx_bytes > self.budget_bytes && self.msgs.len() > self.pinned + 1 {
            let removed = self.msgs.remove(self.pinned);
            self.approx_bytes = self.approx_bytes.saturating_sub(removed.approx_len());
        }
    }

    pub fn messages(&self) -> &[Message] {
        &self.msgs
    }

    pub fn len(&self) -> usize {
        self.msgs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.msgs.is_empty()
    }

    pub fn approx_bytes(&self) -> usize {
        self.approx_bytes
    }

    pub fn clear(&mut self) {
        let systems: Vec<Message> = self.msgs.iter().take(self.pinned).cloned().collect();
        self.approx_bytes = 0;
        self.msgs.clear();
        for s in &systems {
            self.approx_bytes += s.approx_len();
            self.msgs.push(s.clone());
        }
        self.pinned = if self.msgs.is_empty() { 0 } else { 1 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_system_pinned_and_newest() {
        let mut h = History::new(200);
        h.push(Message::system("sys instructions"));
        h.push(Message::user("one"));
        h.push(Message::user("two"));
        h.push(Message::user("three"));
        let roles: Vec<_> = h.messages().iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles.first(), Some(&"system"));
        assert_eq!(h.messages().last().unwrap().content, "three");
    }

    #[test]
    fn evicts_oldest_non_pinned() {
        let mut h = History::new(60);
        h.push(Message::system("S"));
        h.push(Message::user("aaaa"));
        h.push(Message::user("bbbb"));
        h.push(Message::user("cccc"));
        assert_eq!(h.messages()[0].content, "S");
        assert!(!h.messages().iter().any(|m| m.content == "aaaa"), "oldest must be evicted");
    }

    #[test]
    fn never_drops_only_message_even_if_over_budget() {
        let mut h = History::new(10);
        h.push(Message::user("a very long message that exceeds the budget by far"));
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn clear_keeps_system() {
        let mut h = History::new(1000);
        h.push(Message::system("S"));
        h.push(Message::user("u"));
        h.clear();
        assert_eq!(h.len(), 1);
        assert_eq!(h.messages()[0].role.as_str(), "system");
    }
}
