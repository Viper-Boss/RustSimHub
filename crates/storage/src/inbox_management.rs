// SPDX-License-Identifier: AGPL-3.0-only
//! Device-wide logical deletion. Modem storage and message provenance remain intact.
use super::inbox::SmsDisplay;
use super::*;
use rustsimhub_policy::{allows, Principal, Scope};

mod otp;

#[derive(Serialize)]
pub struct SmsOtpFolderStatus {
    pub version: InboxCursor,
    pub head_seq: String,
    pub otp_inbox: u64,
}

#[derive(Serialize)]
pub struct SmsOtpSummary {
    pub id: String,
    pub display: SmsDisplay,
    pub otp_code: String,
}

#[derive(Serialize)]
pub struct SmsOtpPage {
    pub messages: Vec<SmsOtpSummary>,
    pub cursor: InboxCursor,
    pub has_more: bool,
    pub visibility_seq: String,
}

#[derive(Debug, Serialize)]
pub struct SmsVisibility {
    pub sms_id: String,
    pub deleted: bool,
}

#[derive(Serialize)]
pub struct SmsFolderStatus {
    pub version: InboxCursor,
    pub head_seq: String,
    pub inbox: u64,
    pub trash: u64,
}

pub(crate) const PURGED_INBOX: &str = "
CREATE INDEX IF NOT EXISTS inbox_visibility_events ON inbox_events(seq)
WHERE kind IN ('sms_deleted','sms_restored');
CREATE TABLE IF NOT EXISTS inbox_purged (
    sms_id TEXT PRIMARY KEY REFERENCES inbox(id)
) STRICT;
CREATE TABLE IF NOT EXISTS inbox_detached_candidates (
    sms_id TEXT PRIMARY KEY REFERENCES inbox(id)
) STRICT;
CREATE TRIGGER IF NOT EXISTS inbox_purged_cannot_restore
BEFORE DELETE ON inbox_tombstones
WHEN EXISTS(SELECT 1 FROM inbox_purged WHERE sms_id=OLD.sms_id)
BEGIN
    SELECT RAISE(ABORT,'removed SMS cannot be restored');
END;";

pub(super) fn folder_version(connection: &Connection) -> Result<InboxCursor> {
    let (db_epoch, visibility): (String, i64) = connection.query_row(
        "SELECT db_epoch,(SELECT COALESCE(MAX(seq),0) FROM inbox_events WHERE kind IN ('sms_deleted','sms_restored')) FROM meta WHERE singleton=1",
        [], |r| Ok((r.get(0)?,r.get(1)?)),
    )?;
    Ok(InboxCursor {
        db_epoch,
        seq: visibility.to_string(),
    })
}

fn folder_status(connection: &Connection) -> Result<SmsFolderStatus> {
    let (head, total): (i64, i64) =
        connection.query_row("SELECT COALESCE(MAX(seq),0),COUNT(*) FROM inbox", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let deleted: i64 =
        connection.query_row("SELECT COUNT(*) FROM inbox_tombstones", [], |r| r.get(0))?;
    let purged: i64 =
        connection.query_row("SELECT COUNT(*) FROM inbox_purged", [], |r| r.get(0))?;
    Ok(SmsFolderStatus {
        version: folder_version(connection)?,
        head_seq: head.to_string(),
        inbox: u64::try_from(total - deleted).map_err(|_| Error::Corrupt)?,
        trash: u64::try_from(deleted - purged).map_err(|_| Error::Corrupt)?,
    })
}

fn visit_otp(
    connection: &Connection,
    upper: i64,
    mut visit: impl FnMut(&rusqlite::Row<'_>, &str) -> Result<bool>,
) -> Result<()> {
    let mut statement = connection.prepare(
        "SELECT i.id,i.seq,i.sender,i.timestamp,i.body FROM inbox i
         WHERE i.seq<=?1 AND length(i.data)=0
         AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)
         ORDER BY i.seq DESC",
    )?;
    let mut rows = statement.query([upper])?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(4)?;
        if let Some(code) = otp::otp_code(&body) {
            if !visit(row, code)? {
                break;
            }
        }
    }
    Ok(())
}

fn change_sms(
    tx: &rusqlite::Transaction<'_>,
    principal: &Principal,
    id: &str,
    deleted: bool,
) -> Result<usize> {
    let line: i64 = tx
        .query_row("SELECT line_epoch FROM inbox WHERE id=? AND NOT EXISTS(SELECT 1 FROM inbox_purged WHERE sms_id=inbox.id)", [id], |r| r.get(0))
        .optional()?.ok_or(Error::NotFound)?;
    let changed = if deleted {
        tx.execute(
            "INSERT OR IGNORE INTO inbox_tombstones(sms_id,deleted_by) VALUES(?,?)",
            params![id, principal.id],
        )?
    } else {
        tx.execute("DELETE FROM inbox_tombstones WHERE sms_id=?", [id])?
    };
    if changed != 0 {
        tx.execute(
            "INSERT INTO inbox_events(sms_id,line_epoch,kind) VALUES(?,?,?)",
            params![
                id,
                line,
                if deleted {
                    "sms_deleted"
                } else {
                    "sms_restored"
                }
            ],
        )?;
    }
    Ok(changed)
}

fn owner(connection: &Connection, principal: &Principal) -> Result<()> {
    super::auth::checked_owner(connection, principal)?;
    if !allows(principal.scopes, Scope::SmsRead) {
        return Err(Error::Forbidden);
    }
    Ok(())
}

impl Handle {
    pub fn set_sms_deleted(
        &self,
        principal: Principal,
        id: String,
        deleted: bool,
    ) -> Result<SmsVisibility> {
        self.call(move |db| {
            if Uuid::parse_str(&id).is_err() {
                return Err(Error::InvalidInput);
            }
            let tx = db.connection.transaction()?;
            owner(&tx, &principal)?;
            change_sms(&tx, &principal, &id, deleted)?;
            tx.commit()?;
            Ok(SmsVisibility {
                sms_id: id,
                deleted,
            })
        })
    }

    pub fn set_sms_deleted_batch(
        &self,
        principal: Principal,
        ids: Vec<String>,
        deleted: bool,
    ) -> Result<usize> {
        self.call(move |db| {
            let mut unique = std::collections::HashSet::new();
            if ids.is_empty()
                || ids.len() > 32
                || ids
                    .iter()
                    .any(|id| Uuid::parse_str(id).is_err() || !unique.insert(id))
            {
                return Err(Error::InvalidInput);
            }
            let tx = db.connection.transaction()?;
            owner(&tx, &principal)?;
            let mut changed = 0;
            for id in &ids {
                changed += change_sms(&tx, &principal, id, deleted)?;
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    pub fn sms_folder_status(&self, principal: Principal) -> Result<SmsFolderStatus> {
        self.call(move |db| {
            owner(&db.connection, &principal)?;
            folder_status(&db.connection)
        })
    }

    pub fn apply_sms_folder(
        &self,
        principal: Principal,
        expected: InboxCursor,
        head_seq: String,
        purge: bool,
    ) -> Result<u64> {
        self.call(move |db| {
            let tx = db.connection.transaction()?;
            owner(&tx, &principal)?;
            let live = folder_status(&tx)?;
            if live.version.db_epoch != expected.db_epoch || live.version.seq != expected.seq || (!purge && live.head_seq != head_seq) {
                return Err(Error::ResyncRequired);
            }
            if purge {
                // Keep the original source/hash and tombstone for modem deduplication.
                // Older application versions cannot reopen a cleared record.
                tx.execute("INSERT INTO inbox_purged(sms_id) SELECT t.sms_id FROM inbox_tombstones t WHERE NOT EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=t.sms_id)", [])?;
                tx.execute("UPDATE inbox SET sender='',timestamp='',body='',data=X'',duplicate_candidate=NULL WHERE id IN (SELECT sms_id FROM inbox_purged) AND (sender<>'' OR timestamp<>'' OR body<>'' OR length(data)>0 OR duplicate_candidate IS NOT NULL)", [])?;
                // Preserve only the surviving candidate's identity, never the erased
                // parent link. Even timestamp-less mirrors remain candidates if they
                // were already observed before this purge.
                tx.execute("DELETE FROM inbox_detached_candidates WHERE sms_id IN (SELECT sms_id FROM inbox_purged)", [])?;
                tx.execute("INSERT OR IGNORE INTO inbox_detached_candidates(sms_id)
                            SELECT id FROM inbox WHERE duplicate_candidate IN (SELECT sms_id FROM inbox_purged)", [])?;
                tx.execute("UPDATE inbox SET duplicate_candidate=NULL WHERE duplicate_candidate IN (SELECT sms_id FROM inbox_purged)", [])?;
                if live.trash > 0 {
                    tx.execute("INSERT INTO inbox_events(sms_id,line_epoch,kind) SELECT i.id,i.line_epoch,'sms_deleted' FROM inbox i JOIN inbox_purged p ON p.sms_id=i.id ORDER BY i.seq DESC LIMIT 1", [])?;
                }
            } else {
                tx.execute("INSERT INTO inbox_events(sms_id,line_epoch,kind) SELECT id,line_epoch,'sms_deleted' FROM inbox i WHERE NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)", [])?;
                tx.execute("INSERT INTO inbox_tombstones(sms_id,deleted_by) SELECT id,? FROM inbox i WHERE NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)", [principal.id])?;
            }
            tx.commit()?;
            Ok(if purge { live.trash } else { live.inbox })
        })
    }

    pub fn sms_otp_status(&self, principal: Principal) -> Result<SmsOtpFolderStatus> {
        self.call(move |db| {
            let tx = db.connection.transaction()?;
            owner(&tx, &principal)?;
            let version = folder_version(&tx)?;
            let head: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM inbox", [], |row| {
                row.get(0)
            })?;
            let mut otp_inbox = 0;
            visit_otp(&tx, head, |_, _| {
                otp_inbox += 1;
                Ok(true)
            })?;
            tx.commit()?;
            Ok(SmsOtpFolderStatus {
                version,
                head_seq: head.to_string(),
                otp_inbox,
            })
        })
    }

    pub fn sms_otp_recent(&self, before: Option<InboxCursor>, limit: usize) -> Result<SmsOtpPage> {
        self.call(move |db| {
            let tx = db.connection.transaction()?;
            let (db_epoch, from) = super::inbox::position(&tx, before.as_ref(), "inbox", limit)?;
            let visibility_seq = folder_version(&tx)?.seq;
            let upper = if before.is_some() {
                from.saturating_sub(1)
            } else {
                i64::MAX
            };
            let mut seq = from;
            let mut messages = Vec::with_capacity(limit);
            let mut has_more = false;
            visit_otp(&tx, upper, |row, code| {
                if messages.len() == limit {
                    has_more = true;
                    return Ok(false);
                }
                seq = row.get(1)?;
                messages.push(SmsOtpSummary {
                    id: row.get(0)?,
                    display: SmsDisplay {
                        sender: row.get::<_, String>(2)?.chars().take(64).collect(),
                        timestamp: row.get::<_, String>(3)?.chars().take(48).collect(),
                        preview: row.get::<_, String>(4)?.chars().take(96).collect(),
                    },
                    otp_code: code.to_owned(),
                });
                Ok(true)
            })?;
            tx.commit()?;
            Ok(SmsOtpPage {
                messages,
                cursor: InboxCursor {
                    db_epoch,
                    seq: seq.to_string(),
                },
                has_more,
                visibility_seq,
            })
        })
    }

    pub fn apply_sms_otp_folder(
        &self,
        principal: Principal,
        expected_version: InboxCursor,
        head_seq: String,
        expected: u64,
    ) -> Result<u64> {
        self.call(move |db| {
            if expected == 0 {
                return Err(Error::InvalidInput);
            }
            let tx = db.connection.transaction()?;
            owner(&tx, &principal)?;
            let version = folder_version(&tx)?;
            let head: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM inbox", [], |row| {
                row.get(0)
            })?;
            if version.db_epoch != expected_version.db_epoch
                || version.seq != expected_version.seq
                || head.to_string() != head_seq
            {
                return Err(Error::ResyncRequired);
            }
            let mut ids = Vec::new();
            visit_otp(&tx, head, |row, _| {
                ids.push(row.get::<_, String>(0)?);
                Ok(true)
            })?;
            if ids.len() as u64 != expected {
                return Err(Error::ResyncRequired);
            }
            for id in &ids {
                if change_sms(&tx, &principal, id, true)? != 1 {
                    return Err(Error::ResyncRequired);
                }
            }
            tx.commit()?;
            Ok(expected)
        })
    }

    pub fn deleted_inbox(
        &self,
        principal: Principal,
        after: Option<InboxCursor>,
        limit: usize,
    ) -> Result<InboxPage> {
        self.call(move |db| {
            owner(&db.connection, &principal)?;
            let (epoch, mut seq) = super::inbox::position(&db.connection, after.as_ref(), "inbox", limit)?;
            let mut statement = db.connection.prepare(
                "SELECT id,line_epoch,length(data)>0,duplicate_candidate,i.seq,sender,timestamp,substr(body,1,96) FROM inbox i JOIN inbox_tombstones t ON t.sms_id=i.id WHERE i.seq>? AND NOT EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=i.id) ORDER BY i.seq LIMIT ?",
            )?;
            let rows = statement.query_map(params![seq, limit as i64], |r| {
                Ok((super::inbox::list_summary(r)?, r.get::<_, i64>(4)?))
            })?;
            let mut messages = Vec::new();
            for row in rows {
                let (message, next) = row?;
                messages.push(message);
                seq = next;
            }
            Ok(InboxPage { messages, cursor: InboxCursor { db_epoch: epoch, seq: seq.to_string() } })
        })
    }

    pub fn deleted_sms_detail(&self, principal: Principal, id: String) -> Result<SmsDetail> {
        self.call(move |db| {
            owner(&db.connection, &principal)?;
            if Uuid::parse_str(&id).is_err() { return Err(Error::InvalidInput); }
            db.connection.query_row(
                "SELECT id,line_epoch,length(data)>0,duplicate_candidate,sender,timestamp,body,data FROM inbox i JOIN inbox_tombstones t ON t.sms_id=i.id WHERE i.id=? AND NOT EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=i.id)",
                [id],
                |r| Ok(SmsDetail { summary: super::inbox::summary(r)?, sender: r.get(4)?, timestamp: r.get(5)?, text: r.get(6)?, data: r.get(7)? }),
            ).optional()?.ok_or(Error::NotFound)
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Store, Principal, String) {
        let directory = super::super::tests::directory();
        let store = Store::open(directory.path()).unwrap();
        let h = store.handle();
        let owner = h.bootstrap_owner([91; 32]).unwrap();
        let line = h
            .observe_line(LineObservation {
                backend: "fixture".into(),
                fingerprint: Some([1; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let sms = h.receive_sms(message(line)).unwrap();
        (directory, store, owner, sms.id)
    }
    fn message(line: LineEpoch) -> IncomingSms {
        IncomingSms {
            line,
            source: "synthetic-source".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic".into(),
            text: "测试🙂".into(),
            data: vec![],
        }
    }
    #[test]
    fn otp_pages_and_bulk_move_share_the_full_body_and_snapshot() {
        let (directory, store, owner, original) = fixture();
        let h = store.handle();
        let mut line = h.line_epoch().unwrap();
        let mut otps = Vec::new();
        for index in 0..37 {
            if index == 18 {
                line = h
                    .observe_line(LineObservation {
                        backend: "fixture".into(),
                        fingerprint: Some([2; 32]),
                        status: LineStatus::Ready,
                    })
                    .unwrap()
                    .line;
            }
            let mut item = message(line);
            item.source = format!("fixture-otp-{index}");
            item.text = format!("{}您的验证码是 482916。", "身份校验提示".repeat(25));
            item.timestamp = format!("fixture-{index}");
            otps.push(h.receive_sms(item).unwrap().id);
        }
        let mut promotion = message(line);
        promotion.source = "fixture-order".into();
        promotion.text = "Your discount code is 482916".into();
        let promotion = h.receive_sms(promotion).unwrap().id;
        let mut binary = message(line);
        binary.source = "fixture-binary".into();
        binary.text.clear();
        binary.data = b"Your verification code is 482916".to_vec();
        let binary = h.receive_sms(binary).unwrap().id;
        let previous = otps.pop().unwrap();
        h.set_sms_deleted(owner.clone(), previous.clone(), true)
            .unwrap();

        let first = h.sms_otp_recent(None, 16).unwrap();
        assert_eq!(first.messages.len(), 16);
        assert!(first.has_more);
        assert_eq!(first.messages[0].id, otps[35]);
        assert_eq!(first.messages[0].otp_code, "482916");
        assert!(!first.messages[0].display.preview.contains("482916"));
        let second = h.sms_otp_recent(Some(first.cursor), 16).unwrap();
        let third = h.sms_otp_recent(Some(second.cursor), 16).unwrap();
        assert!(second.has_more);
        assert_eq!(third.messages.len(), 4);
        assert!(!third.has_more);
        let all: Vec<_> = first
            .messages
            .into_iter()
            .chain(second.messages)
            .chain(third.messages)
            .map(|message| message.id)
            .collect();
        assert_eq!(all, otps.iter().rev().cloned().collect::<Vec<_>>());

        let stale = h.sms_otp_status(owner.clone()).unwrap();
        assert_eq!(stale.otp_inbox, 36);
        h.set_sms_deleted(owner.clone(), promotion.clone(), true)
            .unwrap();
        h.set_sms_deleted(owner.clone(), promotion.clone(), false)
            .unwrap();
        assert!(matches!(
            h.apply_sms_otp_folder(
                owner.clone(),
                stale.version,
                stale.head_seq,
                stale.otp_inbox
            ),
            Err(Error::ResyncRequired)
        ));
        let stale_head = h.sms_otp_status(owner.clone()).unwrap();
        let mut ordinary = message(line);
        ordinary.source = "fixture-newer".into();
        let ordinary = h.receive_sms(ordinary).unwrap().id;
        assert!(matches!(
            h.apply_sms_otp_folder(
                owner.clone(),
                stale_head.version,
                stale_head.head_seq,
                stale_head.otp_inbox
            ),
            Err(Error::ResyncRequired)
        ));

        let fresh = h.sms_otp_status(owner.clone()).unwrap();
        assert!(matches!(
            h.apply_sms_otp_folder(
                owner.clone(),
                fresh.version.clone(),
                fresh.head_seq.clone(),
                35
            ),
            Err(Error::ResyncRequired)
        ));
        let sqlite = Connection::open(directory.path().join("store.sqlite3")).unwrap();
        sqlite
            .execute_batch(&format!(
                "CREATE TRIGGER stop_otp_fixture BEFORE INSERT ON inbox_tombstones
             WHEN NEW.sms_id='{}' BEGIN SELECT RAISE(ABORT,'injected failure'); END;",
                otps[0],
            ))
            .unwrap();
        assert!(h
            .apply_sms_otp_folder(
                owner.clone(),
                fresh.version.clone(),
                fresh.head_seq.clone(),
                fresh.otp_inbox
            )
            .is_err());
        assert_eq!(h.sms_otp_status(owner.clone()).unwrap().otp_inbox, 36);
        sqlite
            .execute_batch("DROP TRIGGER stop_otp_fixture")
            .unwrap();
        assert_eq!(
            h.apply_sms_otp_folder(
                owner.clone(),
                fresh.version.clone(),
                fresh.head_seq.clone(),
                fresh.otp_inbox
            )
            .unwrap(),
            36
        );
        assert!(matches!(
            h.apply_sms_otp_folder(
                owner.clone(),
                fresh.version,
                fresh.head_seq,
                fresh.otp_inbox
            ),
            Err(Error::ResyncRequired)
        ));
        assert_eq!(h.sms_otp_status(owner.clone()).unwrap().otp_inbox, 0);
        let trash = h.sms_folder_status(owner.clone()).unwrap();
        assert_eq!(trash.trash, 37);
        for id in [original, ordinary, promotion, binary] {
            assert!(h.sms_detail(id).is_ok());
        }
        assert!(h.deleted_sms_detail(owner.clone(), previous).is_ok());
        let restored = otps.pop().unwrap();
        h.set_sms_deleted(owner.clone(), restored, false).unwrap();
        assert_eq!(h.sms_otp_status(owner).unwrap().otp_inbox, 1);
    }

    #[test]
    fn clearing_trash_preserves_inbox_and_dedup_but_erases_payload() {
        let (directory, store, owner, id) = fixture();
        let h = store.handle();
        let line = h.line_epoch().unwrap();
        let mut another = message(line);
        another.source = "fresh".into();
        let visible = h.receive_sms(another).unwrap().id;
        h.set_sms_deleted(owner.clone(), id.clone(), true).unwrap();
        let previous = h.sms_folder_status(owner.clone()).unwrap();
        assert_eq!((previous.inbox, previous.trash), (1, 1));
        assert_eq!(
            h.apply_sms_folder(owner.clone(), previous.version, previous.head_seq, true)
                .unwrap(),
            1
        );
        assert!(h
            .deleted_inbox(owner.clone(), None, 16)
            .unwrap()
            .messages
            .is_empty());
        assert!(matches!(
            h.set_sms_deleted(owner.clone(), id.clone(), false),
            Err(Error::NotFound)
        ));
        assert_eq!(h.sms_detail(visible).unwrap().text, "测试🙂");
        assert_eq!(h.receive_sms(message(line)).unwrap().id, id);
        let db = Connection::open(directory.path().join("store.sqlite3")).unwrap();
        let erased:i64=db.query_row("SELECT length(sender)+length(timestamp)+length(body)+length(data) FROM inbox WHERE id=?",[&id],|r|r.get(0)).unwrap();
        assert_eq!(erased, 0);
        assert!(db
            .execute("DELETE FROM inbox_tombstones WHERE sms_id=?", [id])
            .is_err());
    }

    #[test]
    fn forwarding_recovers_timestamped_candidates_after_legacy_purge_without_exposing_parent() {
        let (directory, store, owner, original) = fixture();
        let h = store.handle();
        let line = h.line_epoch().unwrap();
        let mut mirror = message(line);
        mirror.source = "mirror".into();
        let mirrored = h.receive_sms(mirror).unwrap();
        assert_eq!(mirrored.duplicate_candidate.as_ref(), Some(&original));
        let mut undated = message(line);
        undated.timestamp.clear();
        undated.source = "no-stamp".into();
        let old = h.receive_sms(undated).unwrap();
        h.set_sms_deleted_batch(owner.clone(), vec![original, old.id], true)
            .unwrap();
        let snapshot = h.sms_folder_status(owner.clone()).unwrap();
        h.apply_sms_folder(owner, snapshot.version, snapshot.head_seq, true)
            .unwrap();
        drop(h);
        drop(store);
        // An older release removed the link and had no surviving candidate table.
        let db = Connection::open(directory.path().join("store.sqlite3")).unwrap();
        db.execute_batch("DROP TABLE inbox_detached_candidates")
            .unwrap();
        drop(db);
        let store = Store::open(directory.path()).unwrap();
        let h = store.handle();
        let (detail, duplicate) = h.forwarding_sms_detail(mirrored.id).unwrap();
        assert!(duplicate);
        assert!(detail.summary.duplicate_candidate.is_none());
        let line = h
            .observe_line(LineObservation {
                backend: "fixture".into(),
                fingerprint: Some([1; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let mut fresh = message(line);
        fresh.timestamp.clear();
        fresh.source = "new-source".into();
        let fresh = h.receive_sms(fresh).unwrap();
        assert!(!h.forwarding_sms_detail(fresh.id).unwrap().1);
    }

    #[test]
    fn deleted_or_purged_sms_does_not_reappear_on_mirror_or_sim_reinsert() {
        let (directory, store, owner, id) = fixture();
        let h = store.handle();
        let line1 = h.line_epoch().unwrap();

        // Move to trash (not purged yet).
        h.set_sms_deleted(owner.clone(), id.clone(), true).unwrap();
        let head_after_delete = h.inbox_event_head().unwrap().seq;

        // Same-SIM SM mirror while in trash must not reappear or emit sms_received.
        let mut sm_mirror = message(line1);
        sm_mirror.source = "sm-mirror-1".into();
        assert_eq!(h.receive_sms(sm_mirror).unwrap().id, id);
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 0);
        assert_eq!(h.inbox_event_head().unwrap().seq, head_after_delete);

        // Empty trash (purge).
        let status = h.sms_folder_status(owner.clone()).unwrap();
        assert_eq!(
            h.apply_sms_folder(owner.clone(), status.version, status.head_seq, true)
                .unwrap(),
            1
        );
        let head_after_purge = h.inbox_event_head().unwrap().seq;

        // Same-SIM SM mirror after purge must stay suppressed and keep payload erased.
        let mut sm_after_purge = message(line1);
        sm_after_purge.source = "sm-mirror-2".into();
        assert_eq!(h.receive_sms(sm_after_purge).unwrap().id, id);
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 0);
        assert_eq!(
            h.deleted_inbox(owner.clone(), None, 16)
                .unwrap()
                .messages
                .len(),
            0
        );
        assert_eq!(h.inbox_event_head().unwrap().seq, head_after_purge);

        // Re-insert the same SIM (new line_epoch, same fingerprint [1; 32]).
        let line2 = h
            .observe_line(LineObservation {
                backend: "modem-reinsert".into(),
                fingerprint: Some([1; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        assert!(line2.0 > line1.0);
        let head_after_reinsert = h.inbox_event_head().unwrap().seq;
        let mut reinserted = message(line2);
        reinserted.source = "me-after-reinsert".into();
        assert_eq!(h.receive_sms(reinserted).unwrap().id, id);
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 0);
        assert_eq!(h.inbox_event_head().unwrap().seq, head_after_reinsert);
        let db = Connection::open(directory.path().join("store.sqlite3")).unwrap();
        let erased: i64 = db
            .query_row(
                "SELECT length(sender)+length(timestamp)+length(body)+length(data) FROM inbox WHERE id=?",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(erased, 0);

        // Control 1: same SIM + same body + different timestamp is a genuinely new message.
        let mut new_ts = message(line2);
        new_ts.source = "me-new-ts".into();
        new_ts.timestamp = "2026-01-02T00:00:00Z".into();
        let saved_new_ts = h.receive_sms(new_ts).unwrap();
        assert_ne!(saved_new_ts.id, id);
        assert!(saved_new_ts.duplicate_candidate.is_none());
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 1);

        // Control 2: different SIM with identical payload is a genuinely new message.
        let line_other = h
            .observe_line(LineObservation {
                backend: "modem-other-sim".into(),
                fingerprint: Some([2; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let mut other_sim = message(line_other);
        other_sim.source = "me-other-sim".into();
        let saved_other = h.receive_sms(other_sim).unwrap();
        assert_ne!(saved_other.id, id);
        assert!(saved_other.duplicate_candidate.is_none());
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 2);

        // Control 3: empty timestamp after purge must NOT be silently dropped on a new source.
        let mut empty_ts_1 = message(line_other);
        empty_ts_1.source = "me-empty-1".into();
        empty_ts_1.timestamp = String::new();
        let saved_empty_1 = h.receive_sms(empty_ts_1).unwrap();
        h.set_sms_deleted(owner.clone(), saved_empty_1.id.clone(), true)
            .unwrap();
        let st = h.sms_folder_status(owner.clone()).unwrap();
        h.apply_sms_folder(owner.clone(), st.version, st.head_seq, true)
            .unwrap();
        let mut empty_ts_2 = message(line_other);
        empty_ts_2.source = "me-empty-2".into();
        empty_ts_2.timestamp = String::new();
        let saved_empty_2 = h.receive_sms(empty_ts_2).unwrap();
        assert_ne!(saved_empty_2.id, saved_empty_1.id);
        assert_eq!(h.inbox(None, 16).unwrap().messages.len(), 3);
    }
    #[test]
    fn batch_is_atomic_and_folder_confirmation_refuses_stale_counts() {
        let (_directory, store, owner, id) = fixture();
        let h = store.handle();
        assert!(matches!(
            h.set_sms_deleted_batch(
                owner.clone(),
                vec![id.clone(), Uuid::new_v4().to_string()],
                true
            ),
            Err(Error::NotFound)
        ));
        assert!(h.sms_detail(id.clone()).is_ok());
        let before = h.sms_folder_status(owner.clone()).unwrap();
        let mut newer = message(h.line_epoch().unwrap());
        newer.source = "newer".into();
        h.receive_sms(newer).unwrap();
        assert!(matches!(
            h.apply_sms_folder(owner.clone(), before.version, before.head_seq, false),
            Err(Error::ResyncRequired)
        ));
        let fresh = h.sms_folder_status(owner.clone()).unwrap();
        assert_eq!(
            h.apply_sms_folder(owner.clone(), fresh.version, fresh.head_seq, false)
                .unwrap(),
            2
        );
        assert_eq!(
            h.set_sms_deleted_batch(owner.clone(), vec![id], false)
                .unwrap(),
            1
        );
        let after = h.sms_folder_status(owner).unwrap();
        assert_eq!((after.inbox, after.trash), (1, 1));
    }
    #[test]
    fn recent_inbox_is_newest_first_counts_everything_and_skips_deleted() {
        let (_directory, store, owner, oldest) = fixture();
        let h = store.handle();
        let line = h.line_epoch().unwrap();
        let mut ids = vec![oldest];
        for n in 0..4 {
            let mut sms = message(line);
            sms.source = format!("synthetic-source-{n}");
            sms.text = format!("正文{n}");
            ids.push(h.receive_sms(sms).unwrap().id);
        }
        let first = h.inbox_recent(None, 2).unwrap();
        assert_eq!(first.total, 5);
        assert_eq!(
            first.messages.iter().map(|m| &m.id).collect::<Vec<_>>(),
            [&ids[4], &ids[3]]
        );
        let second = h.inbox_recent(Some(first.cursor.clone()), 2).unwrap();
        assert_eq!(
            second.messages.iter().map(|m| &m.id).collect::<Vec<_>>(),
            [&ids[2], &ids[1]]
        );
        // A row deleted while paging leaves both the page and the count.
        h.set_sms_deleted(owner, ids[0].clone(), true).unwrap();
        let last = h.inbox_recent(Some(second.cursor.clone()), 2).unwrap();
        assert!(last.messages.is_empty());
        assert_eq!(last.total, 4);
        assert_eq!(
            last.cursor.seq, second.cursor.seq,
            "an empty page stays put"
        );
        assert!(h
            .inbox_recent(Some(last.cursor), 2)
            .unwrap()
            .messages
            .is_empty());
        assert_eq!(h.inbox_recent(None, 32).unwrap().messages.len(), 4);
    }
    #[test]
    fn recent_inbox_refuses_bad_limits_and_cursors_from_another_position() {
        let (_directory, store, _owner, _id) = fixture();
        let h = store.handle();
        for limit in [0, 33] {
            assert!(matches!(
                h.inbox_recent(None, limit),
                Err(Error::InvalidInput)
            ));
        }
        let good = h.inbox_recent(None, 1).unwrap().cursor;
        for bad in [
            InboxCursor {
                db_epoch: "other".into(),
                seq: good.seq.clone(),
            },
            InboxCursor {
                db_epoch: good.db_epoch.clone(),
                seq: "999999".into(),
            },
            InboxCursor {
                db_epoch: good.db_epoch.clone(),
                seq: "-1".into(),
            },
        ] {
            assert!(matches!(
                h.inbox_recent(Some(bad), 1),
                Err(Error::ResyncRequired)
            ));
        }
    }
    #[test]
    fn delete_restore_are_idempotent_persistent_and_observer_cannot_undo_them() {
        let (directory, store, owner, id) = fixture();
        let h = store.handle();
        let line = h.line_epoch().unwrap();
        let before = h.inbox_events(None, 32).unwrap().events.len();
        for _ in 0..2 {
            assert!(
                h.set_sms_deleted(owner.clone(), id.clone(), true)
                    .unwrap()
                    .deleted
            );
        }
        assert!(h.inbox(None, 32).unwrap().messages.is_empty());
        assert!(matches!(h.sms_detail(id.clone()), Err(Error::NotFound)));
        assert!(h.indicator_snapshot().unwrap().sms.is_empty());
        assert_eq!(
            h.deleted_sms_detail(owner.clone(), id.clone())
                .unwrap()
                .text,
            "测试🙂"
        );
        assert_eq!(
            h.deleted_inbox(owner.clone(), None, 32).unwrap().messages[0].id,
            id
        );
        assert_eq!(h.receive_sms(message(line)).unwrap().id, id);
        assert!(h.inbox(None, 32).unwrap().messages.is_empty());
        assert_eq!(h.inbox_events(None, 32).unwrap().events.len(), before + 1);
        drop(store);
        let store = Store::open(directory.path()).unwrap();
        let h = store.handle();
        assert!(h.inbox(None, 32).unwrap().messages.is_empty());
        for _ in 0..2 {
            assert!(
                !h.set_sms_deleted(owner.clone(), id.clone(), false)
                    .unwrap()
                    .deleted
            );
        }
        assert_eq!(h.inbox(None, 32).unwrap().messages[0].id, id);
        let kinds: Vec<_> = h
            .inbox_events(None, 32)
            .unwrap()
            .events
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds.iter().filter(|k| *k == "sms_deleted").count(), 1);
        assert_eq!(kinds.iter().filter(|k| *k == "sms_restored").count(), 1);
        assert!(h
            .deleted_inbox(owner, None, 32)
            .unwrap()
            .messages
            .is_empty());
    }
    #[test]
    fn client_even_with_all_scopes_and_stale_owner_cannot_modify_or_read_trash() {
        let (_directory, store, owner, id) = fixture();
        let h = store.handle();
        let client = h
            .approve_client(
                owner.clone(),
                [92; 32],
                rustsimhub_policy::Kind::Client,
                rustsimhub_policy::ALL_SCOPES,
            )
            .unwrap();
        assert!(matches!(
            h.set_sms_deleted(client.clone(), id.clone(), true),
            Err(Error::Forbidden)
        ));
        assert!(matches!(
            h.deleted_inbox(client.clone(), None, 32),
            Err(Error::Forbidden)
        ));
        assert!(matches!(
            h.deleted_sms_detail(client, id.clone()),
            Err(Error::Forbidden)
        ));
        h.call(|db| {
            db.connection.execute(
                "UPDATE principals SET generation=generation+1 WHERE kind='owner'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            h.set_sms_deleted(owner, id.clone(), true),
            Err(Error::Forbidden)
        ));
        assert_eq!(h.inbox(None, 32).unwrap().messages[0].id, id);
    }
    #[test]
    fn failed_event_write_rolls_back_both_delete_and_restore() {
        let (_directory, store, owner, id) = fixture();
        let h = store.handle();
        let before = h.inbox_events(None, 32).unwrap().events.len();
        h.call(|db| { db.connection.execute_batch("CREATE TEMP TRIGGER fail_visibility BEFORE INSERT ON main.inbox_events WHEN NEW.kind IN ('sms_deleted','sms_restored') BEGIN SELECT RAISE(ABORT,'synthetic'); END;")?; Ok(()) }).unwrap();
        assert!(h.set_sms_deleted(owner.clone(), id.clone(), true).is_err());
        assert!(h.sms_detail(id.clone()).is_ok());
        assert!(h
            .deleted_inbox(owner.clone(), None, 32)
            .unwrap()
            .messages
            .is_empty());
        assert_eq!(h.inbox_events(None, 32).unwrap().events.len(), before);
        h.call(|db| {
            db.connection
                .execute_batch("DROP TRIGGER fail_visibility")?;
            Ok(())
        })
        .unwrap();
        h.set_sms_deleted(owner.clone(), id.clone(), true).unwrap();
        h.call(|db| { db.connection.execute_batch("CREATE TEMP TRIGGER fail_visibility BEFORE INSERT ON main.inbox_events BEGIN SELECT RAISE(ABORT,'synthetic'); END;")?; Ok(()) }).unwrap();
        assert!(h.set_sms_deleted(owner.clone(), id.clone(), false).is_err());
        assert!(matches!(h.sms_detail(id.clone()), Err(Error::NotFound)));
        assert_eq!(h.deleted_inbox(owner, None, 32).unwrap().messages[0].id, id);
    }
    #[test]
    fn v5_migration_preserves_records_epoch_cursor_and_autoincrement_high_water() {
        let (directory, store, owner, id) = fixture();
        let old_cursor = store.handle().inbox_events(None, 32).unwrap().cursor;
        drop(store);
        let connection = Connection::open(directory.path().join("store.sqlite3")).unwrap();
        connection
            .execute_batch(
                "DROP TABLE inbox_tombstones; ALTER TABLE inbox_events RENAME TO inbox_events_new;",
            )
            .unwrap();
        let old_events = include_str!("inbox.sql")
            .split_once("CREATE TABLE inbox_events")
            .unwrap()
            .1
            .split_once("PRAGMA user_version")
            .unwrap()
            .0;
        connection
            .execute_batch(&format!("CREATE TABLE inbox_events{old_events}"))
            .unwrap();
        connection.execute_batch("INSERT INTO inbox_events SELECT * FROM inbox_events_new; DROP TABLE inbox_events_new; UPDATE sqlite_sequence SET seq=100 WHERE name='inbox_events'; PRAGMA user_version=5;").unwrap();
        assert!(connection
            .execute(
                "INSERT INTO inbox_events(sms_id,line_epoch,kind) VALUES(?,1,'sms_deleted')",
                [&id]
            )
            .is_err());
        drop(connection);
        let store = Store::open(directory.path()).unwrap();
        let h = store.handle();
        assert_eq!(
            h.inbox_events(None, 32).unwrap().cursor.db_epoch,
            old_cursor.db_epoch
        );
        assert!(h
            .inbox_events(Some(old_cursor.clone()), 32)
            .unwrap()
            .events
            .is_empty());
        assert_eq!(h.sms_detail(id.clone()).unwrap().text, "测试🙂");
        h.set_sms_deleted(owner, id, true).unwrap();
        let events = h.inbox_events(Some(old_cursor), 32).unwrap().events;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].seq, "101");
    }
    #[test]
    fn console_recent_receipt_order_covers_every_page_and_global_visible_count() {
        let (_directory, store, owner, first) = fixture();
        let h = store.handle();
        let mut line = h.line_epoch().unwrap();
        let mut ids = vec![first];
        let times = [
            "2026-11-07T11:00:00+08:00",
            "2020-01-01T00:00:00Z",
            "",
            "bad",
            "2026-11-07T11:00:00",
            "2026-11-07T11:00:00+08:00",
        ];
        for n in 1..128 {
            if n == 64 {
                line = h
                    .observe_line(LineObservation {
                        backend: "fixture".into(),
                        fingerprint: Some([2; 32]),
                        status: LineStatus::Ready,
                    })
                    .unwrap()
                    .line;
            }
            let mut sms = message(line);
            sms.source = format!("console-receipt-{n}");
            sms.timestamp = times[n % times.len()].into();
            if n == 8 {
                sms.text.clear();
                sms.data = vec![1, 2, 3];
            }
            ids.push(h.receive_sms(sms).unwrap().id);
        }
        h.set_sms_deleted(owner.clone(), ids[5].clone(), true)
            .unwrap();
        let raw_count = h
            .call(|db| {
                Ok(db
                    .connection
                    .query_row("SELECT COUNT(*) FROM inbox", [], |r| r.get::<_, i64>(0))?)
            })
            .unwrap();
        assert_eq!(raw_count, 128);
        let mut cursor = None;
        let mut actual = vec![];
        let mut db_epoch = None;
        for _ in 0..9 {
            let page = h.inbox_recent(cursor, 16).unwrap();
            assert_eq!(page.total, 127, "global visible scope includes historical lines and binary rows; excludes exactly one recycle row");
            if let Some(epoch) = &db_epoch {
                assert_eq!(epoch, &page.cursor.db_epoch);
            }
            db_epoch = Some(page.cursor.db_epoch.clone());
            if page.messages.is_empty() {
                break;
            }
            actual.extend(page.messages.into_iter().map(|m| m.id));
            cursor = Some(page.cursor);
        }
        let expected: Vec<_> = ids
            .iter()
            .rev()
            .filter(|id| *id != &ids[5])
            .cloned()
            .collect();
        assert_eq!(
            actual, expected,
            "sender timestamps never reorder receipt cursors or locally sort a partial page"
        );
        assert_eq!(
            actual
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            127
        );
        assert_eq!(h.deleted_inbox(owner, None, 32).unwrap().messages.len(), 1);
        let detail = h.sms_detail(ids[127].clone()).unwrap();
        assert_eq!(
            detail.timestamp,
            times[127 % times.len()],
            "display never edits original sender time"
        );
    }

    #[test]
    fn recent_visibility_sequence_detects_delete_restore_with_equal_total_and_old_clients_ignore_it(
    ) {
        let (_directory, store, owner, id) = fixture();
        let h = store.handle();
        let first = h.inbox_recent(None, 1).unwrap();
        let original_visibility = first.visibility_seq.clone();
        h.set_sms_deleted(owner.clone(), id.clone(), true).unwrap();
        let deleted = h.inbox_recent(None, 1).unwrap();
        assert_eq!(deleted.total, 0);
        assert!(deleted.messages.is_empty());
        assert_ne!(deleted.visibility_seq, original_visibility);
        h.set_sms_deleted(owner.clone(), id.clone(), false).unwrap();
        let restored = h.inbox_recent(None, 1).unwrap();
        assert_eq!(restored.total, first.total);
        assert_eq!(restored.messages[0].id, first.messages[0].id);
        assert_ne!(restored.visibility_seq, original_visibility);
        let unchanged = restored.visibility_seq.clone();
        h.set_sms_deleted(owner, id, false).unwrap();
        assert_eq!(
            h.inbox_recent(None, 1).unwrap().visibility_seq,
            unchanged,
            "idempotent restore and reads never invent a visibility revision"
        );
        #[derive(serde::Deserialize)]
        struct OriginalRecentClient {
            messages: Vec<serde_json::Value>,
            cursor: InboxCursor,
            total: u64,
        }
        let wire = serde_json::to_vec(&restored).unwrap();
        let old: OriginalRecentClient = serde_json::from_slice(&wire).unwrap();
        assert_eq!(old.messages.len(), 1);
        assert_eq!(old.total, 1);
        assert_eq!(old.cursor.seq, restored.cursor.seq);
    }
}
