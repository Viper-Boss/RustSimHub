-- SPDX-License-Identifier: AGPL-3.0-only
-- Only the terminal fact persists. No copy of the number and no backfill.
CREATE TABLE IF NOT EXISTS call_notifications (
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 call_id TEXT NOT NULL UNIQUE REFERENCES calls(id),
 kind TEXT NOT NULL CHECK(kind IN ('missed','answered','rejected','outgoing')),
 ended_at TEXT NOT NULL
) STRICT;

-- Call times are observations, never reconstructed from history or from a
-- later process. A missing watch means that observation was interrupted.
CREATE TABLE IF NOT EXISTS call_clock (
 call_id TEXT PRIMARY KEY REFERENCES calls(id) ON DELETE CASCADE,
 started INTEGER NOT NULL,
 connected INTEGER,
 ended INTEGER,
 continuous INTEGER NOT NULL DEFAULT 1
) STRICT;
CREATE INDEX IF NOT EXISTS clock_day ON call_clock(started);
CREATE TEMP TRIGGER clock_begin AFTER INSERT ON main.calls
WHEN NEW.state!=7 AND NEW.availability='observed'
BEGIN
 INSERT INTO call_clock(call_id,started,connected,continuous)
 VALUES(NEW.id,unixepoch(),NULL,NEW.state IN (0,1,2,3,6));
END;
CREATE TEMP TRIGGER clock_update AFTER UPDATE OF state,availability ON main.calls
WHEN OLD.state!=7
BEGIN
 UPDATE call_clock SET continuous=0 WHERE call_id=NEW.id AND
 (NEW.availability!='observed' OR OLD.availability!='observed' OR
  unixepoch()<COALESCE(connected,started) OR
  NOT EXISTS(SELECT 1 FROM clock_live WHERE id=NEW.id));
 UPDATE call_clock SET connected=unixepoch() WHERE call_id=NEW.id AND connected IS NULL
 AND NEW.state=4 AND continuous AND OLD.state IN (0,1,2,3,6);
 UPDATE call_clock SET ended=unixepoch() WHERE call_id=NEW.id AND NEW.state=7
 AND NEW.availability='observed' AND continuous;
 DELETE FROM clock_live WHERE id=NEW.id AND (NEW.state=7 OR NEW.availability!='observed');
END;
CREATE TEMP TABLE clock_live(id TEXT PRIMARY KEY) STRICT;
CREATE TEMP TRIGGER clock_live_begin AFTER INSERT ON main.calls
WHEN NEW.state IN (0,1,2,3,6) AND NEW.availability='observed'
BEGIN
 INSERT INTO clock_live VALUES(NEW.id);
END;

-- Keep only daily counts, never the sender, recipients or message body.
CREATE TABLE IF NOT EXISTS sms_day (
 day INTEGER PRIMARY KEY, received INTEGER NOT NULL, submitted INTEGER NOT NULL
) STRICT;
CREATE TEMP TRIGGER sms_count_received AFTER INSERT ON main.inbox
BEGIN
 INSERT INTO sms_day VALUES((unixepoch()+28800)/86400,1,0)
 ON CONFLICT(day) DO UPDATE SET received=received+1;
 DELETE FROM sms_day WHERE day < (unixepoch()+28800)/86400-7;
END;
CREATE TEMP TRIGGER sms_count_sent AFTER UPDATE OF state ON main.sms_operations
WHEN OLD.state!='submitted' AND NEW.state='submitted'
BEGIN
 INSERT INTO sms_day VALUES((unixepoch()+28800)/86400,0,1)
 ON CONFLICT(day) DO UPDATE SET submitted=submitted+1;
 DELETE FROM sms_day WHERE day < (unixepoch()+28800)/86400-7;
END;

-- Watch only new objects on this connection. A restart or a gap in
-- observation disqualifies a live call. Old app slots do not run these triggers.
CREATE TEMP TABLE call_watch (
 call_id TEXT PRIMARY KEY,
 connected INTEGER NOT NULL,
 dialed INTEGER NOT NULL,
 control_id TEXT,
 rejected INTEGER NOT NULL DEFAULT 0,
 pending_end TEXT
) STRICT;
CREATE TEMP TRIGGER notify_start AFTER INSERT ON main.calls
WHEN NEW.direction IN (1,2) AND NEW.state!=7 AND NEW.availability='observed'
BEGIN
 INSERT INTO call_watch(call_id,connected,dialed)
 VALUES(NEW.id,NEW.state=4,NEW.state IN (1,2,4));
END;
CREATE TEMP TRIGGER notify_progress AFTER UPDATE OF state,availability ON main.calls
WHEN NEW.state!=7 OR NEW.availability!='observed'
BEGIN
 DELETE FROM call_watch WHERE call_id=NEW.id
   AND (NEW.availability!='observed' OR pending_end IS NOT NULL);
 UPDATE call_watch SET connected=connected OR NEW.state=4,
   dialed=dialed OR NEW.state IN (1,2,4) WHERE call_id=NEW.id;
END;

-- A permit is only intent, and a cleanup hangup uses INSERT, not this UPDATE.
CREATE TEMP TRIGGER notify_control AFTER UPDATE OF phase ON main.call_operations
WHEN NEW.phase='permitted' AND NEW.action IN ('accept','hangup')
 AND EXISTS(SELECT 1 FROM calls WHERE id=NEW.call_id AND direction=1
            AND state IN (3,6) AND availability='observed')
BEGIN
 UPDATE call_watch SET control_id=NEW.id,rejected=0 WHERE call_id=NEW.call_id;
END;

-- Only direct confirmation following a successful local hangup is evidence
-- of rejection. A later Unknown -> Submitted reconciliation proves only that
-- the call ended. Core may observe the terminal state before confirming.
CREATE TEMP TRIGGER notify_rejected AFTER UPDATE OF state ON main.call_operations
WHEN NEW.action='hangup' AND OLD.phase='permitted' AND OLD.state='submitting'
 AND NEW.phase='resolved' AND NEW.state='submitted'
BEGIN
 UPDATE call_watch SET rejected=1 WHERE call_id=NEW.call_id AND control_id=NEW.id;
 INSERT INTO call_notifications(call_id,kind,ended_at)
 SELECT call_id,'rejected',pending_end FROM call_watch
 WHERE call_id=NEW.call_id AND control_id=NEW.id AND pending_end IS NOT NULL;
 DELETE FROM call_watch
 WHERE call_id=NEW.call_id AND control_id=NEW.id AND pending_end IS NOT NULL;
END;

-- State 6 is a second caller waiting during another call. Unanswered, it is
-- missed like any other, as the status light already reports.
CREATE TEMP TRIGGER notify_finish AFTER UPDATE OF state ON main.calls
WHEN OLD.state!=7 AND NEW.state=7 AND NEW.availability='observed'
BEGIN
 INSERT INTO call_notifications(call_id,kind,ended_at)
 SELECT NEW.id, CASE WHEN NEW.direction=2 THEN 'outgoing'
                     WHEN connected THEN 'answered'
                     WHEN rejected THEN 'rejected' ELSE 'missed' END,
        strftime('%Y-%m-%dT%H:%M:%SZ','now')
 FROM call_watch WHERE call_id=NEW.id AND (
   (NEW.direction=2 AND dialed) OR
   (NEW.direction=1 AND (connected OR (OLD.state IN (3,6) AND (control_id IS NULL OR rejected))))
 );
 UPDATE call_watch SET pending_end=strftime('%Y-%m-%dT%H:%M:%SZ','now')
 WHERE call_id=NEW.id AND OLD.state IN (3,6) AND NOT connected AND NOT rejected
 AND EXISTS(SELECT 1 FROM call_operations WHERE id=control_id
            AND action='hangup' AND phase='permitted' AND state='submitting');
 DELETE FROM call_watch WHERE call_id=NEW.id AND pending_end IS NULL;
END;
