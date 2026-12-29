// SPDX-License-Identifier: AGPL-3.0-only
//! Bounded keyset scan. No persistent text index, query log, read marker or modem access.
use super::inbox::{position, summary, SmsDisplay};
use super::*;
use rustsimhub_domain::sms_search::{SmsField, SmsQuery};

const RESULTS: usize = 16;
const SCAN: usize = 256;

#[cfg(all(test, target_os = "linux"))]
mod tests;

#[derive(Serialize)]
pub struct SmsSearchPage {
    pub messages: Vec<SmsSummary>,
    /// Last row inspected, which need not itself match the query.
    pub cursor: InboxCursor,
    pub visibility_seq: String,
    pub has_more: bool,
}

fn current_card(db: &Connection, line: LineEpoch) -> Result<Vec<u8>> {
    db.query_row(
        "SELECT o.sim_fingerprint FROM meta m, line_observation o
         WHERE m.singleton=1 AND o.singleton=1 AND m.line_epoch=? AND o.status='ready'
         AND length(o.sim_fingerprint)=32",
        [checked_line(line)?],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(Error::StaleLine)
}

// Return a character offset in the original text, even when a lowercase
// mapping changes the number of code points or the UTF-8 byte length.
fn locate(text: &str, term: &str, lower: &str) -> Option<usize> {
    if let Some(i) = text.find(term) {
        return Some(text[..i].chars().count());
    }
    let mut offset = text.to_lowercase().find(lower)?;
    for (i, c) in text.chars().enumerate() {
        let width = c.to_lowercase().map(char::len_utf8).sum::<usize>();
        if offset < width {
            return Some(i);
        }
        offset -= width;
    }
    None
}

fn excerpt(text: &str, hit: usize) -> String {
    let start = hit.saturating_sub(20);
    let mut chars = text.chars().skip(start);
    let mut out = if start == 0 {
        String::new()
    } else {
        "…".into()
    };
    out.extend(chars.by_ref().take(96));
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn display(row: &rusqlite::Row<'_>, query: &SmsQuery, lower: &str) -> Result<Option<SmsDisplay>> {
    let sender: String = row.get(5)?;
    let sender_match = match query.field {
        SmsField::Any | SmsField::Sender => locate(&sender, &query.term, lower),
        SmsField::ExactSender if sender == query.term => Some(0),
        _ => None,
    };
    let search_body =
        matches!(query.field, SmsField::Any | SmsField::Body) && !row.get::<_, bool>(2)?;
    if sender_match.is_none() && !search_body {
        return Ok(None);
    }
    let body: String = row.get(7)?;
    let hit = if search_body {
        locate(&body, &query.term, lower)
    } else {
        None
    };
    if sender_match.is_none() && hit.is_none() {
        return Ok(None);
    }
    Ok(Some(SmsDisplay {
        sender: sender.chars().take(64).collect(),
        timestamp: row.get::<_, String>(6)?.chars().take(48).collect(),
        preview: excerpt(&body, hit.unwrap_or(0)),
    }))
}

impl Handle {
    pub fn sms_search(&self, query: SmsQuery) -> Result<SmsSearchPage> {
        if !query.valid() {
            return Err(Error::InvalidInput);
        }
        let lower = query.term.to_lowercase();
        self.call(move |db| {
            let tx = db.connection.transaction()?;
            let (epoch, from) = position(&tx, query.before.as_ref(), "inbox", RESULTS)?;
            let visibility_seq = inbox_management::folder_version(&tx)?.seq;
            if query.visibility_seq.as_ref().is_some_and(|v| *v != visibility_seq) {
                return Err(Error::ResyncRequired);
            }
            let card = query.current_line.map(|line| current_card(&tx, line)).transpose()?;
            let upper = if query.before.is_some() { from } else { i64::MAX };
            let mut seq = from;
            let mut messages = Vec::new();
            let mut has_more = false;
            {
                // Test eligibility in the projection, not the WHERE clause. Even
                // an archive of only deleted or other-card rows yields promptly.
                let mut stmt = tx.prepare(
                    "SELECT id,line_epoch,length(data)>0,duplicate_candidate,seq,sender,timestamp,body,
                     (?2 IS NULL OR sim_fingerprint=?2)
                     AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=inbox.id)
                     AND NOT EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=inbox.id)
                     FROM inbox WHERE seq<?1 ORDER BY seq DESC LIMIT ?3",
                )?;
                let mut rows = stmt.query(params![upper, card, (SCAN + 1) as i64])?;
                let mut seen = 0;
                while let Some(row) = rows.next()? {
                    if seen == SCAN || messages.len() == RESULTS {
                        has_more = true;
                        break;
                    }
                    seen += 1;
                    seq = row.get(4)?;
                    if row.get::<_, bool>(8)? {
                        if let Some(display) = display(row, &query, &lower)? {
                            let mut item = summary(row)?;
                            item.display = Some(display);
                            messages.push(item);
                        }
                    }
                }
            }
            tx.commit()?;
            Ok(SmsSearchPage {
                messages,
                cursor: InboxCursor { db_epoch: epoch, seq: seq.to_string() },
                visibility_seq,
                has_more,
            })
        })
    }
}
