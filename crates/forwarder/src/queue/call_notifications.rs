// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

// Keep the SMS offset and the call notification offset independent. Receipts outlive
// rule edits and contain no caller number, even after the delivery is pruned.
pub(super) const CURSOR_TABLE: &str = "call_cursor (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 generation INTEGER NOT NULL CHECK(generation>0),
 cursor INTEGER NOT NULL CHECK(cursor>=0)
) STRICT";
pub(super) const RECEIPT_TABLE: &str = "receipt_call (
 seq INTEGER PRIMARY KEY REFERENCES jobs(seq) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('missed_call','answered_call','rejected_call','outgoing_call'))
) STRICT";

pub(super) fn ensure(conn: &Connection) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {CURSOR_TABLE};
         CREATE TABLE IF NOT EXISTS {RECEIPT_TABLE};"
    ))?;
    Ok(())
}

impl Queue {
    pub(super) fn call_cursor(&self, generation: i64) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT cursor FROM call_cursor WHERE singleton=1 AND generation=?",
                [generation],
                |r| r.get(0),
            )
            .map_err(|_| Error::Stale)
    }

    pub(super) fn capture_calls(
        &mut self,
        binding: &Binding,
        generation: u64,
        reader: &rustsimhub_storage::Handle,
        line: LineEpoch,
    ) -> Result<usize> {
        let at = InboxCursor {
            db_epoch: binding.realm.clone(),
            seq: self.call_cursor(generation as i64)?.to_string(),
        };
        let events = reader
            .call_notifications_after(at, 16)
            .map_err(|e| match e {
                rustsimhub_storage::Error::ResyncRequired => Error::Stale,
                _ => Error::Storage,
            })?;
        let mut count = 0;
        for event in events {
            let live = reader.line_status().map_err(|_| Error::Storage)?;
            if live.status != rustsimhub_storage::LineStatus::Ready || live.line != line {
                return Err(Error::Stale);
            }
            let at = InboxCursor {
                db_epoch: binding.realm.clone(),
                seq: event.seq,
            };
            let message = (event.line == line).then_some(Message {
                id: event.id,
                line: event.line,
                sender: event.number,
                timestamp: event.timestamp,
                body: String::new(),
                duplicate_candidate: false,
                binary: false,
            });
            use rustsimhub_storage::CallNotificationKind;
            let share = match event.kind {
                CallNotificationKind::Missed => Share::MissedCall,
                CallNotificationKind::Answered => Share::AnsweredCall,
                CallNotificationKind::Rejected => Share::RejectedCall,
                CallNotificationKind::Outgoing => Share::OutgoingCall,
            };
            count += self.ingest_event(binding, generation, at, message.as_ref(), Some(share))?;
        }
        Ok(count)
    }
}
