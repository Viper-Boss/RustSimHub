// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStatus {
    Unavailable,
    Absent,
    Locked,
    Observing,
    Ready,
}
impl LineStatus {
    fn name(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Absent => "absent",
            Self::Locked => "locked",
            Self::Observing => "observing",
            Self::Ready => "ready",
        }
    }
}
// Trusted adapter input; never expose the fingerprint or backend in public responses.
pub struct LineObservation {
    pub backend: String,
    pub fingerprint: Option<[u8; 32]>,
    pub status: LineStatus,
}
#[derive(Debug, Serialize)]
pub struct LineView {
    pub line: LineEpoch,
    pub status: LineStatus,
}
pub struct IncomingSms {
    pub line: LineEpoch,
    pub source: String,
    pub sender: String,
    pub timestamp: String,
    pub text: String,
    pub data: Vec<u8>,
}
#[derive(Debug, Clone, Serialize)]
pub struct SmsSummary {
    pub id: String,
    pub line: LineEpoch,
    pub binary: bool,
    pub duplicate_candidate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<SmsDisplay>,
}
/// Bounded list presentation; canonical full content remains in SmsDetail.
#[derive(Clone, Serialize)]
pub struct SmsDisplay {
    pub sender: String,
    pub timestamp: String,
    pub preview: String,
}
impl std::fmt::Debug for SmsDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SmsDisplay([redacted])")
    }
}
// No Debug: reading a message must not accidentally log its contents.
#[derive(Serialize)]
pub struct SmsDetail {
    pub summary: SmsSummary,
    pub sender: String,
    pub timestamp: String,
    pub text: String,
    pub data: Vec<u8>,
}
pub use rustsimhub_domain::InboxCursor;
/// Trusted observer metadata only, never serialized in public message responses.
pub struct SavedSource {
    pub source: String,
    pub content_hash: [u8; 32],
}
pub struct SourceSnapshot {
    pub maximum_incarnation: u64,
    pub sources: Vec<SavedSource>,
}
#[derive(Debug, Serialize)]
pub struct InboxPage {
    pub messages: Vec<SmsSummary>,
    pub cursor: InboxCursor,
}
/// Receipt-sequence descending across the device archive, not SMS sender time.
/// Cursor, visible rows, total and visibility_seq come from one read transaction.
/// total excludes the recycle bin but includes historical lines. visibility_seq
/// is the original deletion/restoration event high water, not an authorization.
#[derive(Debug, Serialize)]
pub struct RecentInboxPage {
    pub messages: Vec<SmsSummary>,
    pub cursor: InboxCursor,
    pub total: u64,
    pub visibility_seq: String,
}
#[derive(Debug, Serialize)]
pub struct InboxEvent {
    pub seq: String,
    pub sms_id: Option<String>,
    pub line: LineEpoch,
    pub kind: String,
}
#[derive(Serialize)]
pub struct InboxEvents {
    pub events: Vec<InboxEvent>,
    pub cursor: InboxCursor,
}

pub(super) fn position(
    c: &Connection,
    after: Option<&InboxCursor>,
    table: &str,
    limit: usize,
) -> Result<(String, i64)> {
    if !(1..=32).contains(&limit) {
        return Err(Error::InvalidInput);
    }
    let epoch: String = c.query_row("SELECT db_epoch FROM meta WHERE singleton=1", [], |r| {
        r.get(0)
    })?;
    let seq = if let Some(a) = after {
        if a.db_epoch != epoch
            || a.seq.is_empty()
            || a.seq.len() > 19
            || !a.seq.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Error::ResyncRequired);
        }
        let seq = a.seq.parse::<i64>().map_err(|_| Error::ResyncRequired)?;
        let max: i64 = c.query_row(
            &format!("SELECT COALESCE(MAX(seq),0) FROM {table}"),
            [],
            |r| r.get(0),
        )?;
        if seq > max {
            return Err(Error::ResyncRequired);
        }
        seq
    } else {
        0
    };
    Ok((epoch, seq))
}
pub(super) fn summary(r: &rusqlite::Row<'_>) -> rusqlite::Result<SmsSummary> {
    Ok(SmsSummary {
        id: r.get(0)?,
        line: LineEpoch(r.get::<_, i64>(1)? as u64),
        binary: r.get(2)?,
        duplicate_candidate: r.get(3)?,
        display: None,
    })
}
pub(super) fn list_summary(r: &rusqlite::Row<'_>) -> rusqlite::Result<SmsSummary> {
    let mut value = summary(r)?;
    value.display = Some(SmsDisplay {
        sender: r.get::<_, String>(5)?.chars().take(64).collect(),
        timestamp: r.get::<_, String>(6)?.chars().take(48).collect(),
        preview: r.get(7)?,
    });
    Ok(value)
}
/// Message IDs with the cursor position just after each of them.
pub type CardInbox = Vec<(String, InboxCursor)>;

impl Handle {
    /// Restore source identities only within the same verified bus/MM/SIM line epoch.
    pub fn saved_sources(&self, line: LineEpoch, paths: Vec<String>) -> Result<SourceSnapshot> {
        self.call(move |db| {
            if paths.len()>4096 || paths.iter().any(|p|p.len()>224 || !p.starts_with("/org/freedesktop/ModemManager1/SMS/") || p.bytes().any(|b|!(b.is_ascii_alphanumeric()||b==b'/'||b==b'_'))){return Err(Error::InvalidInput);}
            if db.line_view()?.line!=line || db.line_view()?.status!=LineStatus::Ready{return Err(Error::StaleLine);}
            let maximum:i64=db.connection.query_row("SELECT COALESCE(MAX(CAST(substr(source,instr(source,'#')+1) AS INTEGER)),0) FROM inbox WHERE line_epoch=? AND instr(source,'#')>0",[checked_line(line)?],|r|r.get(0))?;
            if maximum<0 || maximum==i64::MAX{return Err(Error::Full);}
            let mut sources=Vec::new();
            for path in paths {
                let value:Option<(String,Vec<u8>)>=db.connection.query_row("SELECT source,content_hash FROM inbox WHERE line_epoch=? AND source>=? AND source<? ORDER BY seq DESC LIMIT 1",params![checked_line(line)?,format!("{path}#"),format!("{path}$")],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
                if let Some((source,hash))=value {
                    let content_hash:[u8;32]=hash.try_into().map_err(|_|Error::Corrupt)?;
                    sources.push(SavedSource{source,content_hash});
                }
            }
            Ok(SourceSnapshot{maximum_incarnation:maximum as u64,sources})
        })
    }
    /// Trusted nonblocking local fence, checked on the single writer immediately before mutation.
    pub fn observe_line_if(
        &self,
        input: LineObservation,
        guard: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<LineView> {
        self.call(move |db| {
            if guard() {
                db.observe(input)
            } else {
                Err(Error::StaleLine)
            }
        })
    }
    pub fn receive_sms_if(
        &self,
        input: IncomingSms,
        guard: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<SmsSummary> {
        self.call(move |db| {
            if guard() {
                db.receive(input)
            } else {
                Err(Error::StaleLine)
            }
        })
    }
    pub fn observe_line(&self, input: LineObservation) -> Result<LineView> {
        self.call(move |db| db.observe(input))
    }
    pub fn line_status(&self) -> Result<LineView> {
        self.call(|db| db.line_view())
    }
    pub fn current_sim_fingerprint(&self) -> Result<(LineEpoch, String, Option<[u8; 32]>)> {
        self.call(|db| {
            let (line, status, raw): (i64, String, Option<Vec<u8>>) = db.connection.query_row(
                "SELECT m.line_epoch, o.status, o.sim_fingerprint FROM meta m, line_observation o WHERE m.singleton=1 AND o.singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let fingerprint = match raw {
                Some(bytes) => Some(bytes.try_into().map_err(|_| Error::Corrupt)?),
                None => None,
            };
            Ok((LineEpoch(line.try_into().map_err(|_| Error::Corrupt)?), status, fingerprint))
        })
    }
    pub fn receive_sms(&self, input: IncomingSms) -> Result<SmsSummary> {
        self.call(move |db| db.receive(input))
    }
    pub fn inbox(&self, after: Option<InboxCursor>, limit: usize) -> Result<InboxPage> {
        self.call(move |db| {
        let (epoch, mut seq)=position(&db.connection,after.as_ref(),"inbox",limit)?;
        let mut stmt=db.connection.prepare("SELECT id,line_epoch,length(data)>0,duplicate_candidate,seq,sender,timestamp,substr(body,1,96) FROM inbox WHERE seq>? AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=inbox.id) ORDER BY seq LIMIT ?")?;
        let rows=stmt.query_map(params![seq,limit as i64],|r|Ok((list_summary(r)?,r.get::<_,i64>(4)?)))?;
        let mut messages=Vec::new(); for row in rows {let (s,n)=row?; messages.push(s);seq=n;}
        Ok(InboxPage{messages,cursor:InboxCursor{db_epoch:epoch,seq:seq.to_string()}})
    })
    }
    /// Text messages of the current card, oldest first, across every line epoch
    /// of that card. A modem lists its stored messages again after a cold boot;
    /// such dated copies are left out, because the first record stands for them.
    /// Also returns the card this page belongs to.
    pub fn card_inbox(
        &self,
        after: InboxCursor,
        limit: usize,
    ) -> Result<Option<([u8; 32], CardInbox)>> {
        self.call(move |db| {
            let (epoch, seq) = position(&db.connection, Some(&after), "inbox", limit)?;
            let card: Option<Vec<u8>> = db.connection.query_row(
                "SELECT sim_fingerprint FROM line_observation WHERE singleton=1",
                [],
                |r| r.get(0),
            )?;
            let Some(card) = card else { return Ok(None) };
            let card: [u8; 32] = card.try_into().map_err(|_| Error::Corrupt)?;
            let mut stmt = db.connection.prepare(
                "SELECT i.id,i.seq FROM inbox i WHERE i.seq>?1 AND i.sim_fingerprint=?2
                 AND length(i.data)=0
                 AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)
                 AND NOT EXISTS(SELECT 1 FROM inbox p WHERE p.sim_fingerprint=i.sim_fingerprint
                  AND p.content_hash=i.content_hash AND p.seq<i.seq
                  AND trim(i.timestamp,char(9,10,11,12,13,32))<>'')
                 ORDER BY i.seq LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![seq, card.as_slice(), limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    InboxCursor {
                        db_epoch: epoch.clone(),
                        seq: r.get::<_, i64>(1)?.to_string(),
                    },
                ))
            })?;
            Ok(Some((card, rows.collect::<rusqlite::Result<_>>()?)))
        })
    }
    pub fn inbox_recent(
        &self,
        before: Option<InboxCursor>,
        limit: usize,
    ) -> Result<RecentInboxPage> {
        self.call(move |db| {
            let tx = db.connection.transaction()?;
            let (epoch, from) = position(&tx, before.as_ref(), "inbox", limit)?;
            let upper = if before.is_some() { from } else { i64::MAX };
            let total: i64 = tx.query_row(
                "SELECT COUNT(*) FROM inbox WHERE NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=inbox.id)",
                [],
                |r| r.get(0),
            )?;
            // Reuse the original events written in the same delete/restore
            // transactions. A delete followed by restore can keep COUNT equal
            // while invalidating an old page. Scope matches the whole archive.
            let visibility: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq),0) FROM inbox_events WHERE kind IN ('sms_deleted','sms_restored')",
                [],
                |r| r.get(0),
            )?;
            let (messages, seq) = {
                let mut stmt = tx.prepare("SELECT id,line_epoch,length(data)>0,duplicate_candidate,seq,sender,timestamp,substr(body,1,96) FROM inbox WHERE seq<? AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=inbox.id) ORDER BY seq DESC LIMIT ?")?;
                let rows = stmt.query_map(params![upper, limit as i64], |r| {
                    Ok((list_summary(r)?, r.get::<_, i64>(4)?))
                })?;
                let (mut messages, mut seq) = (Vec::new(), from);
                for row in rows {
                    let (summary, next) = row?;
                    messages.push(summary);
                    seq = next;
                }
                (messages, seq)
            };
            tx.commit()?;
            Ok(RecentInboxPage {
                messages,
                cursor: InboxCursor { db_epoch: epoch, seq: seq.to_string() },
                total: total as u64,
                visibility_seq: visibility.to_string(),
            })
        })
    }
    pub fn sms_detail(&self, id: String) -> Result<SmsDetail> {
        self.visible_detail(id, false).map(|(detail, _)| detail)
    }

    /// Internal forwarding decision only. Do not expose purged parent IDs or
    /// change the visible SMS summary. Read both facts in one SQLite snapshot.
    pub fn forwarding_sms_detail(&self, id: String) -> Result<(SmsDetail, bool)> {
        self.visible_detail(id, true)
    }

    fn visible_detail(&self, id: String, forwarding: bool) -> Result<(SmsDetail, bool)> {
        self.call(move |db| {
            if Uuid::parse_str(&id).is_err() {
                return Err(Error::InvalidInput);
            }
            // Older stores already cleared candidate links on purge. Recover
            // only exact, timestamped matches on the same SIM. Without a stamp
            // a different source observed *after* purge can be a new message.
            db.connection
                .query_row(
                    "SELECT i.id,i.line_epoch,length(i.data)>0,i.duplicate_candidate,
                        i.sender,i.timestamp,i.body,i.data,
                        CASE WHEN ?2 THEN EXISTS(
                            SELECT 1 FROM inbox_detached_candidates d WHERE d.sms_id=i.id
                        ) ELSE 0 END,
                        CASE WHEN ?2 THEN EXISTS(
                            SELECT 1 FROM inbox p JOIN inbox_purged x ON x.sms_id=p.id
                            WHERE p.sim_fingerprint=i.sim_fingerprint
                              AND p.content_hash=i.content_hash AND p.seq<i.seq
                        ) ELSE 0 END
                 FROM inbox i WHERE i.id=?1
                  AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)",
                    params![id, forwarding],
                    |r| {
                        let detail = SmsDetail {
                            summary: summary(r)?,
                            sender: r.get(4)?,
                            timestamp: r.get(5)?,
                            text: r.get(6)?,
                            data: r.get(7)?,
                        };
                        let candidate = detail.summary.duplicate_candidate.is_some()
                            || r.get::<_, bool>(8)?
                            || (!detail.timestamp.trim().is_empty() && r.get::<_, bool>(9)?);
                        Ok((detail, candidate))
                    },
                )
                .optional()?
                .ok_or(Error::NotFound)
        })
    }
    /// A consumer can start at the committed tail without reading historical
    /// bodies. The realm and sequence are sampled on the same SQLite actor.
    pub fn inbox_event_head(&self) -> Result<InboxCursor> {
        self.call(move |db| {
            let epoch: String = db.connection.query_row(
                "SELECT db_epoch FROM meta WHERE singleton=1",
                [],
                |r| r.get(0),
            )?;
            let seq: i64 = db.connection.query_row(
                "SELECT coalesce(max(seq),0) FROM inbox_events",
                [],
                |r| r.get(0),
            )?;
            Ok(InboxCursor {
                db_epoch: epoch,
                seq: seq.to_string(),
            })
        })
    }
    pub fn inbox_events(&self, after: Option<InboxCursor>, limit: usize) -> Result<InboxEvents> {
        self.call(move |db| {
        let (epoch,mut seq)=position(&db.connection,after.as_ref(),"inbox_events",limit)?;
        let mut stmt=db.connection.prepare("SELECT seq,sms_id,line_epoch,kind FROM inbox_events WHERE seq>? ORDER BY seq LIMIT ?")?;
        let rows=stmt.query_map(params![seq,limit as i64],|r|Ok(InboxEvent{seq:r.get::<_,i64>(0)?.to_string(),sms_id:r.get(1)?,line:LineEpoch(r.get::<_,i64>(2)? as u64),kind:r.get(3)?}))?;
        let mut events=Vec::new(); for row in rows {let e=row?; seq=e.seq.parse().map_err(|_|Error::Corrupt)?;events.push(e);}
        Ok(InboxEvents{events,cursor:InboxCursor{db_epoch:epoch,seq:seq.to_string()}})
    })
    }
}
impl Database {
    fn line_view(&self) -> Result<LineView> {
        let (line,status):(i64,String)=self.connection.query_row("SELECT m.line_epoch,o.status FROM meta m,line_observation o WHERE m.singleton=1 AND o.singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let status = serde_json::from_value(serde_json::Value::String(status))
            .map_err(|_| Error::Corrupt)?;
        Ok(LineView {
            line: LineEpoch(line as u64),
            status,
        })
    }
    fn observe(&mut self, input: LineObservation) -> Result<LineView> {
        if input.backend.len() > 256
            || input.backend.is_empty()
            || (matches!(input.status, LineStatus::Ready | LineStatus::Observing)
                && input.fingerprint.is_none())
        {
            return Err(Error::InvalidInput);
        }
        let (backend, key, status): (String, Option<Vec<u8>>, String) = self.connection.query_row(
            "SELECT backend,sim_fingerprint,status FROM line_observation WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let changed = backend != input.backend
            || key.as_deref() != input.fingerprint.as_ref().map(|v| v.as_slice());
        if !changed && status == input.status.name() {
            return self.line_view();
        }
        let mut line = self.line_view()?.line;
        let tx = self.connection.transaction()?;
        if changed {
            line = LineEpoch(line.0.checked_add(1).ok_or(Error::Full)?);
            Self::change_line_in(&tx, checked_line(line)?)?;
        }
        tx.execute(
            "UPDATE line_observation SET backend=?,sim_fingerprint=?,status=? WHERE singleton=1",
            params![
                input.backend,
                input.fingerprint.as_ref().map(|v| v.as_slice()),
                input.status.name()
            ],
        )?;
        tx.execute(
            "INSERT INTO inbox_events(sms_id,line_epoch,kind) VALUES(NULL,?,?)",
            params![
                checked_line(line)?,
                if changed {
                    "line_changed"
                } else {
                    "line_status"
                }
            ],
        )?;
        tx.commit()?;
        self.line_view()
    }
    fn receive(&mut self, input: IncomingSms) -> Result<SmsSummary> {
        if input.source.is_empty()
            || input.source.len() > 256
            || input.sender.len() > 256
            || input.timestamp.len() > 128
            || input.text.len() > 4096
            || input.data.len() > 4096
            || (!input.text.is_empty() && !input.data.is_empty())
        {
            return Err(Error::InvalidInput);
        }
        let tx = self.connection.transaction()?;
        let (line,status,key):(i64,String,Option<Vec<u8>>)=tx.query_row("SELECT m.line_epoch,o.status,o.sim_fingerprint FROM meta m,line_observation o WHERE m.singleton=1 AND o.singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if checked_line(input.line)? != line || status != "ready" {
            return Err(Error::StaleLine);
        }
        let key = key.ok_or(Error::StaleLine)?;
        let hash = Sha256::digest(
            serde_json::to_vec(&(
                input.sender.as_str(),
                input.timestamp.as_str(),
                input.text.as_str(),
                &input.data,
            ))
            .map_err(|_| Error::InvalidInput)?,
        );
        let prior:Option<(SmsSummary,Vec<u8>)>=tx.query_row("SELECT id,line_epoch,length(data)>0,duplicate_candidate,content_hash FROM inbox WHERE line_epoch=? AND source=?",params![line,input.source],|r|Ok((summary(r)?,r.get(4)?))).optional()?;
        if let Some((s, h)) = prior {
            if h.as_slice() != hash.as_slice() {
                return Err(Error::Conflict);
            }
            return Ok(s);
        }
        // If this exact (sim_fingerprint, content_hash) with a non-empty timestamp was already
        // deleted or purged and no visible copy remains, honor the user's deletion across SIM
        // re-insertion and dual storage (ME/SM) without restoring erased payload or emitting a
        // new sms_received event. When timestamp is empty we cannot prove a different source is
        // the same old message, so preserve it to avoid silently dropping a real new SMS.
        if !input.timestamp.trim().is_empty() {
            let has_visible: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox i WHERE i.sim_fingerprint=? AND i.content_hash=? AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id))",
                params![key, hash.as_slice()],
                |r| r.get(0),
            )?;
            if !has_visible {
                let deleted: Option<SmsSummary> = tx
                    .query_row(
                        "SELECT i.id,i.line_epoch,length(i.data)>0,i.duplicate_candidate FROM inbox i WHERE i.sim_fingerprint=? AND i.content_hash=? AND (EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id) OR EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=i.id)) ORDER BY i.seq DESC LIMIT 1",
                        params![key, hash.as_slice()],
                        summary,
                    )
                    .optional()?;
                if let Some(mut suppressed) = deleted {
                    suppressed.binary = !input.data.is_empty();
                    return Ok(suppressed);
                }
            }
        }
        // Preserve every new source, including equal content. Candidate is an annotation, not a dedup decision.
        let candidate:Option<String>=tx.query_row("SELECT id FROM inbox WHERE sim_fingerprint=? AND content_hash=? AND NOT EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=inbox.id) ORDER BY seq DESC LIMIT 1",params![key,hash.as_slice()],|r|r.get(0)).optional()?;
        let id = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO inbox(id,line_epoch,sim_fingerprint,source,content_hash,sender,timestamp,body,data,duplicate_candidate) VALUES(?,?,?,?,?,?,?,?,?,?)",params![id,line,key,input.source,hash.as_slice(),input.sender,input.timestamp,input.text,input.data,candidate])?;
        tx.execute(
            "INSERT INTO inbox_events(sms_id,line_epoch,kind) VALUES(?,?,'sms_received')",
            params![id, line],
        )?;
        tx.commit()?;
        Ok(SmsSummary {
            id,
            line: input.line,
            binary: !input.data.is_empty(),
            duplicate_candidate: candidate,
            display: None,
        })
    }
}
