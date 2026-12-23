// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallNotificationKind {
    Missed,
    Answered,
    Rejected,
    Outgoing,
}

/// Private forwarding input. Never serialize or log the number as an event.
pub struct CallNotification {
    pub kind: CallNotificationKind,
    pub seq: String,
    pub id: String,
    pub line: LineEpoch,
    pub number: String,
    pub timestamp: String,
}

pub type NasMissedPage = (Vec<(String, String, String)>, i64);

impl Handle {
    /// Page backwards from a stable sequence boundary. Zero starts at the newest.
    ///
    /// `line` must be the current one. Every cold boot starts a new line epoch
    /// for the same card, so calls are matched by card and not by epoch.
    pub fn nas_missed(&self, line: u64, since_ms: i64, before: i64) -> Result<NasMissedPage> {
        if before < 0 {
            return Err(Error::InvalidInput);
        }
        self.call(move |db| {
            let mut q = db.connection.prepare(
                "SELECT c.id,c.number,m.ended_at,m.seq FROM call_notifications m
                 JOIN calls c ON c.id=m.call_id
                 WHERE c.fingerprint=(SELECT sim_fingerprint FROM line_observation WHERE singleton=1)
                 AND ?1=(SELECT line_epoch FROM meta WHERE singleton=1)
                 AND c.state=7 AND m.kind='missed'
                 AND unixepoch(m.ended_at)*1000>=?2 AND (?3=0 OR m.seq<?3)
                 AND NOT EXISTS(SELECT 1 FROM call_history_hidden h WHERE h.id=c.id)
                 ORDER BY m.seq DESC LIMIT 24",
            )?;
            let rows = q.query_map(params![line as i64, since_ms, before], |r| {
                Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get::<_, i64>(3)?))
            })?;
            let mut records = Vec::new();
            let mut cursor = 0;
            for row in rows {
                let (record, seq) = row?;
                records.push(record);
                cursor = seq;
            }
            if records.len() < 24 {
                cursor = 0;
            }
            Ok((records, cursor))
        })
    }
    /// Include hidden events in the watermark, even though they are not deliverable.
    pub fn call_notification_head(&self) -> Result<InboxCursor> {
        self.call(|db| {
            Ok(db.connection.query_row(
                "SELECT db_epoch,(SELECT COALESCE(MAX(seq),0) FROM call_notifications)
                 FROM meta WHERE singleton=1",
                [],
                |row| {
                    Ok(InboxCursor {
                        db_epoch: row.get(0)?,
                        seq: row.get::<_, i64>(1)?.to_string(),
                    })
                },
            )?)
        })
    }

    pub fn call_notifications_after(
        &self,
        after: InboxCursor,
        limit: usize,
    ) -> Result<Vec<CallNotification>> {
        self.call(move |db| {
            let c = &db.connection;
            let (_, seq) = inbox::position(c, Some(&after), "call_notifications", limit)?;
            let mut query = c.prepare(
                "SELECT m.seq,c.id,c.line_epoch,c.number,m.ended_at,m.kind
                 FROM call_notifications m JOIN calls c ON c.id=m.call_id
                 WHERE m.seq>? AND c.state=7 AND
                 NOT EXISTS(SELECT 1 FROM call_history_hidden h WHERE h.id=m.call_id)
                 ORDER BY m.seq LIMIT ?",
            )?;
            let rows = query.query_map(params![seq, limit as i64], |r| {
                Ok(CallNotification {
                    kind: match r.get::<_, String>(5)?.as_str() {
                        "missed" => CallNotificationKind::Missed,
                        "answered" => CallNotificationKind::Answered,
                        "rejected" => CallNotificationKind::Rejected,
                        "outgoing" => CallNotificationKind::Outgoing,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                    seq: r.get::<_, i64>(0)?.to_string(),
                    id: r.get(1)?,
                    line: LineEpoch(r.get::<_, i64>(2)? as u64),
                    number: r.get(3)?,
                    timestamp: r.get(4)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }
}
