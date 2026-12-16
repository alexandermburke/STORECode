//! Ask a team to save before its terminals close, and track who confirmed.
//! A confirmation is an agent's own claim, so the reviewer still decides.
use crate::relay::Message;
use std::collections::{BTreeMap, BTreeSet};

/// The request each agent gets in its inbox.
pub const REQUEST: &str = "\
The reviewer is ending this team. Your terminal is about to close.\n\
1. Start no new work or assignments. Finish or undo any half-made edit, so files are consistent.\n\
2. Save everything to disk, including notes or a handoff log if this project keeps one.\n\
3. Stop servers and other processes you started.\n\
4. Do not commit or push unless you were already asked to.\n\
5. Then use send_message to reviewer with reply_to set to this message ID. Start the text with \
the word SAVED, then one line on what is unfinished. Send it only once everything is saved. \
If you cannot save something, start with NOT SAVED and say why.";

/// Sent when the reviewer keeps the team after asking it to save.
pub const RESUME: &str =
    "The reviewer is keeping this team open. Ignore the request to wrap up and continue your task.";

#[derive(Debug, Default)]
pub struct WrapUp {
    /// The request's message ID for each agent asked.
    asked: BTreeMap<String, u64>,
    saved: BTreeSet<String>,
}

impl WrapUp {
    pub fn new(asked: BTreeMap<String, u64>) -> Self {
        Self {
            asked,
            saved: BTreeSet::new(),
        }
    }

    /// Record confirmations. They stay recorded after old messages expire.
    /// An agent that later says otherwise is waiting again.
    pub fn observe(&mut self, messages: &[Message]) {
        for m in messages.iter().filter(|m| m.to == "reviewer") {
            let Some(&asked) = self.asked.get(&m.from) else {
                continue;
            };
            if m.id <= asked || m.reply_to.is_some_and(|id| id != asked) {
                continue;
            }
            let mut words = m
                .body
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty());
            match words.next().map(str::to_lowercase).as_deref() {
                Some("saved") => {
                    self.saved.insert(m.from.clone());
                }
                Some("not")
                    if words
                        .next()
                        .is_some_and(|w| w.eq_ignore_ascii_case("saved")) =>
                {
                    self.saved.remove(&m.from);
                }
                _ => {}
            }
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.keys().cloned().collect()
    }

    pub fn saved(&self, agent: &str) -> bool {
        self.saved.contains(agent)
    }

    /// Running agents that have not confirmed. An exited agent has nothing
    /// left to save.
    pub fn waiting<'a>(&self, running: &[&'a str]) -> Vec<&'a str> {
        running
            .iter()
            .copied()
            .filter(|name| !self.saved(name))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: u64, from: &str, body: &str, reply_to: Option<u64>) -> Message {
        Message {
            id,
            from: from.into(),
            to: "reviewer".into(),
            body: body.into(),
            reply_to,
        }
    }

    #[test]
    fn only_a_clear_confirmation_after_the_request_counts() {
        let running = ["a", "b"];
        let mut wrap = WrapUp::new([("a".into(), 5), ("b".into(), 6)].into());
        wrap.observe(&[
            msg(4, "a", "SAVED", None),
            msg(7, "a", "Will do, saving now", Some(5)),
            msg(8, "b", "NOT SAVED: disk full", Some(6)),
            msg(9, "stranger", "SAVED", None),
            msg(10, "b", "SAVED", Some(2)),
        ]);
        assert_eq!(wrap.waiting(&running), ["a", "b"]);
        wrap.observe(&[msg(11, "a", "**Saved.** Tests remain.", Some(5))]);
        assert_eq!(wrap.waiting(&running), ["b"]);
        // The message may expire, and an exited agent no longer blocks.
        wrap.observe(&[]);
        assert!(wrap.saved("a"));
        assert!(wrap.waiting(&["a"]).is_empty());
        wrap.observe(&[msg(12, "a", "Not saved after all", None)]);
        assert_eq!(wrap.waiting(&running), ["a", "b"]);
    }

    #[test]
    fn nobody_is_ready_before_the_request_is_delivered() {
        let mut wrap = WrapUp::default();
        wrap.observe(&[msg(1, "a", "SAVED", None)]);
        assert_eq!(wrap.waiting(&["a"]), ["a"]);
    }
}
