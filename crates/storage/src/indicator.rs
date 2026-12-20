// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only bounded projection; indicator read marks do not change business schema.

use super::*;
#[derive(Default)]
pub struct IndicatorSnapshot {
    pub sms: Vec<String>,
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
            let mut s = db.connection.prepare("SELECT id FROM inbox WHERE line_epoch=(SELECT line_epoch FROM meta WHERE singleton=1) AND NOT EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=inbox.id) ORDER BY seq LIMIT 32769")?;
            for row in s.query_map([], |r| r.get::<_, String>(0))? { value.sms.push(row?); }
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
