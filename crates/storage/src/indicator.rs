// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only bounded projection; indicator read marks do not change business schema.

use super::*;
#[derive(Default)]
pub struct IndicatorSnapshot {
    pub sms: Vec<String>,
    /// Older, newer IDs in insertion order. Only visible, timestamped copies
    /// on this exact SIM and line epoch qualify. No payload leaves storage.
    pub sms_copies: Vec<(String, String)>,
    pub calls: Vec<(String, i32, i32)>,
}
impl Handle {
    pub fn indicator_version(&self) -> Result<(i64, i64, i64, i64)> {
        self.call(|db| {
            Ok(db.connection.query_row(
                "SELECT line_epoch,(SELECT COALESCE(MAX(seq),0) FROM inbox_events),(SELECT COALESCE(MAX(seq),0) FROM call_events),(SELECT COUNT(*) FROM call_history_hidden) FROM meta WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
    }
    pub fn indicator_snapshot(&self) -> Result<IndicatorSnapshot> {
        self.call(|db| {
            let mut value = IndicatorSnapshot::default();
            let mut s = db.connection.prepare(
                "SELECT i.id, p.id, p.timestamp FROM inbox i LEFT JOIN inbox p
                 ON p.id=i.duplicate_candidate AND p.seq<i.seq
                 AND p.line_epoch=i.line_epoch AND p.sim_fingerprint=i.sim_fingerprint
                 AND p.content_hash=i.content_hash AND p.timestamp=i.timestamp
                 AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=p.id)
                 WHERE i.line_epoch=(SELECT line_epoch FROM meta WHERE singleton=1)
                 AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)
                 ORDER BY i.seq LIMIT 32769",
            )?;
            for row in s.query_map([], |r| {
                // Use the same whitespace rule as inbox ingestion.
                let parent = match r.get::<_, Option<String>>(2)? {
                    Some(ts) if !ts.trim().is_empty() => r.get::<_, Option<String>>(1)?,
                    _ => None,
                };
                Ok((r.get::<_, String>(0)?, parent))
            })? {
                let (id, parent) = row?;
                if let Some(parent) = parent {
                    value.sms_copies.push((parent, id.clone()));
                }
                value.sms.push(id);
            }
            let mut s = db.connection.prepare("SELECT id,direction,state FROM calls WHERE (state<>7 OR (NOT EXISTS(SELECT 1 FROM call_notifications n WHERE n.call_id=calls.id AND n.kind IN ('answered','rejected')) AND NOT EXISTS(SELECT 1 FROM call_clock k WHERE k.call_id=calls.id AND k.connected IS NOT NULL))) AND line_epoch=(SELECT line_epoch FROM meta WHERE singleton=1) AND (availability='observed' OR state=7) AND NOT EXISTS(SELECT 1 FROM call_history_hidden h WHERE h.id=calls.id) ORDER BY seq LIMIT 32769")?;
            for row in s.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,i32>(1)?,r.get::<_,i32>(2)?)))? { value.calls.push(row?); }
            if value.sms.len()>32768 || value.calls.len()>32768 { return Err(Error::Full); }
            Ok(value)
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn only_linked_visible_timestamped_copies_on_the_same_line_share_read_state() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let store = Store::open(dir.path()).unwrap();
        let h = store.handle();
        h.call(|db| {
            db.connection.execute_batch("
                INSERT INTO inbox(id,line_epoch,sim_fingerprint,source,content_hash,sender,timestamp,body,data,duplicate_candidate)
                VALUES('a',1,zeroblob(32),'a',zeroblob(32),'s','10','x',X'',NULL),
                      ('b',1,zeroblob(32),'b',zeroblob(32),'s','10','x',X'','a'),
                      ('c',1,zeroblob(32),'c',zeroblob(32),'s','10','x',X'','b'),
                      ('other',2,zeroblob(32),'d',zeroblob(32),'s','10','x',X'',NULL),
                      ('e',1,zeroblob(32),'e',zeroblob(32),'s','10','x',X'','other'),
                      ('f',1,randomblob(32),'f',zeroblob(32),'s','10','x',X'','a'),
                      ('g',1,zeroblob(32),'g',randomblob(32),'s','10','y',X'','a'),
                      ('h',1,zeroblob(32),'h',zeroblob(32),'s','','x',X'',NULL),
                      ('i',1,zeroblob(32),'i',zeroblob(32),'s','','x',X'','h'),
                      ('j',1,zeroblob(32),'j',zeroblob(32),'s',char(9),'x',X'',NULL),
                      ('k',1,zeroblob(32),'k',zeroblob(32),'s',char(9),'x',X'','j'),
                      ('l',1,zeroblob(32),'l',zeroblob(32),'s','11','x',X'','a');")?;
            Ok(())
        }).unwrap();
        let copies = h.indicator_snapshot().unwrap().sms_copies;
        assert_eq!(copies, [("a".into(), "b".into()), ("b".into(), "c".into())]);
        let owner = h.bootstrap_owner([5; 32]).unwrap();
        h.call(move |db| {
            db.connection.execute(
                "INSERT INTO inbox_tombstones(sms_id,deleted_by) VALUES('b',?)",
                [owner.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(h.indicator_snapshot().unwrap().sms_copies.is_empty());
    }
    #[test]
    fn projection_tracks_current_line_and_version_without_changing_business_schema() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let store = Store::open(dir.path()).unwrap();
        let h = store.handle();
        h.call(|db|{
            db.connection.execute_batch("
                INSERT INTO inbox(id,line_epoch,sim_fingerprint,source,content_hash,sender,timestamp,body,data)
                VALUES('sms-one',1,zeroblob(32),'one',zeroblob(32),'synthetic','0','one',X''),
                      ('sms-two',2,zeroblob(32),'two',zeroblob(32),'synthetic','0','two',X'');
                INSERT INTO calls(id,line_epoch,backend,source,fingerprint,number,direction,state,reason,availability)
                VALUES('call-one',1,'fixture','one',zeroblob(32),'',1,7,0,'observed'),
                      ('call-two',2,'fixture','two',zeroblob(32),'',1,7,0,'observed');")?;
            Ok(())
        }).unwrap();
        let first = h.indicator_version().unwrap();
        let s = h.indicator_snapshot().unwrap();
        assert_eq!(s.sms, ["sms-one"]);
        assert_eq!(s.calls[0].0, "call-one");
        h.change_line(LineEpoch(2)).unwrap();
        let next = h.indicator_version().unwrap();
        assert_ne!(first, next);
        let s = h.indicator_snapshot().unwrap();
        assert_eq!(s.sms, ["sms-two"]);
        // Confirmed ended calls (state=7) on the current line survive
        // availability=reconciling so unacknowledged missed calls persist
        // across calls_unavailable and database reopen, while old lines stay isolated.
        assert_eq!(s.calls, [("call-two".into(), 1, 7)]);
        // A ringing call (state=3) must stop flashing once unavailable.
        h.call(|db| {
            db.connection.execute(
                "INSERT INTO calls(id,line_epoch,backend,source,fingerprint,number,direction,state,reason,availability)
                 VALUES('ring-two',2,'fixture','ring',zeroblob(32),'',1,3,0,'observed')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(h.indicator_snapshot().unwrap().calls.len(), 2);
        h.calls_unavailable(vec!["ring-two".into(), "call-two".into()])
            .unwrap();
        assert_eq!(
            h.indicator_snapshot().unwrap().calls,
            [("call-two".into(), 1, 7)]
        );
        drop(h);
        drop(store);
        let reopened = Store::open(dir.path()).unwrap();
        let h = reopened.handle();
        assert_eq!(
            h.indicator_snapshot().unwrap().calls,
            [("call-two".into(), 1, 7)]
        );
        let before_hide = h.indicator_version().unwrap();
        h.call(|db| {
            db.connection
                .execute("INSERT INTO call_history_hidden(id) VALUES('call-two')", [])?;
            Ok(())
        })
        .unwrap();
        assert_ne!(h.indicator_version().unwrap(), before_hide);
        assert!(h.indicator_snapshot().unwrap().calls.is_empty());
        h.call(|db| {
            let version: i64 = db
                .connection
                .pragma_query_value(None, "user_version", |r| r.get(0))?;
            assert_eq!(version, 6);
            Ok(())
        })
        .unwrap();
    }
}
