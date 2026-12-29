// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only search. Never derive Debug for a query containing private text.
use crate::{InboxCursor, LineEpoch};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmsField {
    Any,
    Sender,
    Body,
    ExactSender,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmsQuery {
    pub field: SmsField,
    pub term: String,
    /// Set only for the current SIM filter. Resolved by storage, never a card ID.
    pub current_line: Option<LineEpoch>,
    pub before: Option<InboxCursor>,
    pub visibility_seq: Option<String>,
}

impl SmsQuery {
    pub fn valid(&self) -> bool {
        !self.term.is_empty()
            && self.term.trim() == self.term
            && self.term.chars().count() <= 64
            && !self.term.chars().any(char::is_control)
            && self.before.is_some() == self.visibility_seq.is_some()
            && self.before.as_ref().is_none_or(|c| c.seq != "0")
            && self
                .current_line
                .is_none_or(|line| (1..=i64::MAX as u64).contains(&line.0))
    }
}
