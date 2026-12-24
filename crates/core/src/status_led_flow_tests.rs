// SPDX-License-Identifier: AGPL-3.0-only
//! Follow synthetic records from the business store to the resulting colours.
use super::*;
use rustsimhub_domain::LineEpoch;
use rustsimhub_status_led::{BusinessInput, Color, Inputs, Policy};
use rustsimhub_storage::{
    CallObservation, IncomingSms, LineObservation, LineStatus, SendContext, Store,
};

const FINGERPRINT: [u8; 32] = [7; 32];
const SMS_ONLY: &[Color] = &[Color::Yellow, Color::Purple];
const CALL_ONLY: &[Color] = &[Color::Red, Color::Purple];
const BOTH: &[Color] = &[Color::Red, Color::Yellow, Color::Purple];

struct Device {
    dir: tempfile::TempDir,
    store: Option<Store>,
    state: Mutex<State>,
    receipts: Vec<(String, bool, bool)>,
    policy: Policy,
    now: Instant,
    clock: u64,
    /// Changes with every cold boot, which starts a new line epoch.
    boot: String,
}
impl Device {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let mut device = Self {
            store: Some(Store::open(dir.path()).unwrap()),
            dir,
            state: Mutex::default(),
            receipts: vec![],
            policy: Policy::default(),
            now: Instant::now(),
            clock: 0,
            boot: "synthetic".into(),
        };
        device.line();
        // Adopt an empty baseline, as the first start does.
        assert_eq!(device.after(0), &[Color::Blue]);
        device
    }
    fn handle(&self) -> rustsimhub_storage::Handle {
        self.store.as_ref().unwrap().handle()
    }
    fn line(&self) -> LineEpoch {
        self.handle()
            .observe_line(LineObservation {
                backend: self.boot.clone(),
                fingerprint: Some(FINGERPRINT),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line
    }
    fn sms(&self, n: usize) -> String {
        self.handle()
            .receive_sms(IncomingSms {
                line: self.line(),
                source: format!("/org/freedesktop/ModemManager1/SMS/{n}#{n}"),
                sender: "synthetic".into(),
                timestamp: format!("synthetic-{n}"),
                text: format!("message {n}"),
                data: vec![],
            })
            .unwrap()
            .id
    }
    fn call(&self, source: &str, state: i32) -> String {
        let context = SendContext {
            line: self.line(),
            backend: self.boot.clone(),
            owner: ":1.1".into(),
            modem: "/org/freedesktop/ModemManager1/Modem/0".into(),
            fingerprint: FINGERPRINT,
        };
        let observation = CallObservation {
            source: source.into(),
            number: "synthetic".into(),
            direction: 1,
            state,
            reason: 0,
        };
        self.handle()
            .observe_call(context, observation, || true)
            .unwrap()
            .id
    }
    fn missed(&self, source: &str) -> String {
        self.call(source, 3);
        self.call(source, 7)
    }
    fn ledger(&self) -> std::path::PathBuf {
        self.dir.path().join("indicator-read.json")
    }
    fn mark(&self, sms: bool, id: &str) {
        let mut s = self.state.lock().unwrap();
        let ledger = s.ledger.as_mut().unwrap();
        (if sms {
            &mut ledger.sms
        } else {
            &mut ledger.calls
        })
        .insert(id.into());
        s.dirty = true;
    }
    /// A read made on the NAS, over the same path as the paired client.
    fn nas_read(&self, sms: &str) {
        let mut s = self.state.lock().unwrap();
        let epoch = s.version.unwrap().0 as u64;
        let key = endpoint("nas", sms);
        let body = serde_json::json!({"sms":{key.as_str():true},"calls":{}});
        assert_eq!(
            read_batch(&mut s, "nas", epoch, &body).unwrap()["sms"][&key],
            true
        );
    }
    /// The two processes restart. Only files survive.
    fn restart(&mut self) {
        self.store = None;
        self.store = Some(Store::open(self.dir.path()).unwrap());
        self.state = Mutex::default();
        self.policy = Policy::default();
        self.line();
    }
    /// Colours of one full notification period, without repeats or gaps.
    fn after(&mut self, seconds: u64) -> Vec<Color> {
        self.now += Duration::from_secs(seconds);
        self.clock += seconds * 1000;
        let mut hint = observe(
            &self.state,
            &self.ledger(),
            &self.handle(),
            |ids| {
                self.receipts
                    .iter()
                    .filter(|r| ids.contains(&r.0))
                    .cloned()
                    .collect()
            },
            self.now,
        )
        .unwrap();
        hint.expires_ms = self.clock + 10_000;
        // Read it exactly as the indicator process does.
        let hint: BusinessInput =
            serde_json::from_slice(&serde_json::to_vec(&hint).unwrap()).unwrap();
        let hint = hint.fresh(self.clock).unwrap();
        let input = Inputs {
            unread_sms: hint.unread_sms,
            missed_calls: hint.missed_calls,
            ringing: hint.ringing,
            wifi_connected: true,
            wifi_internet: true,
            internet: true,
            ..Inputs::default()
        };
        let mut seen = vec![];
        for _ in 0..1500 {
            let color = self.policy.frame(input, self.clock, None);
            if color != Color::Off && !seen.contains(&color) {
                seen.push(color);
            }
            self.clock += 20;
        }
        self.now += Duration::from_secs(30);
        seen
    }
}
fn with_base(notice: &[Color]) -> Vec<Color> {
    notice.iter().copied().chain([Color::Blue]).collect()
}

#[test]
fn forwarded_sms_never_alerts_and_does_not_silence_a_missed_call() {
    let mut d = Device::new();
    let sms = d.sms(1);
    d.missed("one");
    d.receipts = vec![(sms, true, false)];
    assert_eq!(d.after(0), with_base(CALL_ONLY));
    assert_eq!(d.after(60), with_base(CALL_ONLY));
    d.restart();
    assert_eq!(d.after(0), with_base(CALL_ONLY));
}

#[test]
fn receipt_cleanup_waits_for_durable_reads_and_keeps_calls_manual() {
    let mut d = Device::new();
    let sms = d.sms(1);
    let already = d.sms(2);
    let missed = d.missed("unanswered");
    d.after(0);
    d.mark(true, &already);
    let ids = [sms.clone(), already.clone()];
    {
        let _guard = d.state.lock().unwrap();
        assert!(matches!(
            persist_confirmed_sms_in(&d.state, &d.ledger(), &ids),
            Err(Error::Busy)
        ));
    }
    let bad = d.dir.path().join("absent/ledger");
    // Even an in-memory positive mark needs to survive a failed prior flush.
    assert!(persist_confirmed_sms_in(&d.state, &bad, &ids[1..]).is_err());
    assert!(persist_confirmed_sms_in(&d.state, &bad, &ids).is_err());
    {
        let s = d.state.lock().unwrap();
        assert!(s.dirty);
        assert_eq!(s.ledger.as_ref().unwrap().sms, [already].into());
    }
    d.restart();
    assert!(matches!(
        persist_confirmed_sms_in(&d.state, &d.ledger(), &ids),
        Err(Error::Busy)
    ));
    d.after(0);
    persist_confirmed_sms_in(&d.state, &d.ledger(), &ids).unwrap();
    // Retry after an interrupted prune, then a cold boot with no receipts.
    persist_confirmed_sms_in(&d.state, &d.ledger(), &ids).unwrap();
    d.boot = "next boot".into();
    d.restart();
    let copy = d.sms(1);
    assert_ne!(copy, sms);
    assert_eq!(d.after(0), with_base(CALL_ONLY));
    assert_eq!(d.after(60), with_base(CALL_ONLY));
    d.mark(false, &missed);
    assert_eq!(d.after(0), [Color::Blue]);
}

#[test]
fn pruning_an_old_delivery_never_marks_a_different_sim_read() {
    let mut d = Device::new();
    let old = d.sms(1);
    let line = d
        .handle()
        .observe_line(LineObservation {
            backend: d.boot.clone(),
            fingerprint: Some([9; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line;
    let current = d
        .handle()
        .receive_sms(IncomingSms {
            line,
            source: "/org/freedesktop/ModemManager1/SMS/1#1".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic-1".into(),
            text: "message 1".into(),
            data: vec![],
        })
        .unwrap()
        .id;
    assert_ne!(old, current);
    persist_confirmed_sms_in(&d.state, &d.ledger(), &[old]).unwrap();
    d.after(0);
    assert_eq!(d.after(60), with_base(SMS_ONLY));
    assert!(!d
        .state
        .lock()
        .unwrap()
        .ledger
        .as_ref()
        .unwrap()
        .sms
        .contains(&current));
}

#[test]
fn failed_sms_and_missed_call_clear_independently_in_either_order() {
    for sms_first in [true, false] {
        let mut d = Device::new();
        let sms = d.sms(1);
        let call = d.missed("one");
        d.receipts = vec![(sms.clone(), false, false)];
        d.after(0);
        assert_eq!(d.after(0), with_base(BOTH));
        // Both survive a restart, which leaves the ended call "reconciling".
        d.restart();
        d.after(0);
        assert_eq!(d.after(0), with_base(BOTH));
        if sms_first {
            d.nas_read(&sms);
            assert_eq!(d.after(0), with_base(CALL_ONLY));
            d.mark(false, &call);
        } else {
            d.mark(false, &call);
            assert_eq!(d.after(0), with_base(SMS_ONLY));
            d.nas_read(&sms);
        }
        assert_eq!(d.after(0), [Color::Blue]);
        d.restart();
        d.after(0);
        assert_eq!(d.after(0), [Color::Blue]);
    }
}

#[test]
fn clearing_one_message_or_call_keeps_the_others_of_its_kind() {
    let mut d = Device::new();
    let (first, second) = (d.sms(1), d.sms(2));
    let (one, two) = (d.missed("one"), d.missed("two"));
    d.after(0);
    d.mark(true, &first);
    d.mark(false, &one);
    assert_eq!(d.after(0), with_base(BOTH));
    d.nas_read(&second);
    assert_eq!(d.after(0), with_base(CALL_ONLY));
    d.mark(false, &two);
    assert_eq!(d.after(0), [Color::Blue]);
}

#[test]
fn answered_calls_never_count_as_missed_and_ringing_wins_while_active() {
    let mut d = Device::new();
    d.sms(1);
    d.call("one", 3);
    d.after(0);
    assert_eq!(d.after(0), [Color::White]);
    d.call("one", 4);
    assert_eq!(d.after(0), with_base(SMS_ONLY));
    d.call("one", 7);
    assert_eq!(d.after(0), with_base(SMS_ONLY));
    d.restart();
    d.after(0);
    assert_eq!(d.after(0), with_base(SMS_ONLY));
}

#[test]
fn reads_are_accepted_while_receipts_are_being_queried() {
    let mut d = Device::new();
    let sms = d.sms(1);
    let call = d.missed("one");
    d.after(0);
    let accepted = std::cell::Cell::new(false);
    observe(
        &d.state,
        &d.ledger(),
        &d.handle(),
        |_| {
            d.nas_read(&sms);
            let s = d.state.lock().unwrap();
            assert!(s
                .snapshot
                .as_ref()
                .unwrap()
                .calls
                .iter()
                .any(|c| c.0 == call));
            accepted.set(true);
            vec![]
        },
        d.now,
    )
    .unwrap();
    assert!(accepted.get());
    // The read made in between is kept, not overwritten by the older view.
    assert_eq!(d.after(0), with_base(CALL_ONLY));
}

#[test]
fn only_a_missed_call_stays_unread_whatever_was_forwarded() {
    use rustsimhub_storage::CallNotificationKind::*;
    let mut device = Device::new();
    let from = device.handle().call_notification_head().unwrap();
    let missed = device.missed("rang-out");
    device.call("picked-up", 3);
    device.call("picked-up", 4);
    device.call("picked-up", 7);
    // A second caller gives up while the first call goes on.
    device.call("first", 3);
    device.call("first", 4);
    let waiting = {
        device.call("second", 6);
        device.call("second", 7)
    };
    device.call("first", 7);
    let notices = device.handle().call_notifications_after(from, 16).unwrap();
    let kinds: Vec<_> = notices.iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [Missed, Answered, Missed, Answered]);
    // Every notice was delivered. Delivery is not the owner reading it.
    for notice in &notices {
        device.receipts.push((notice.id.clone(), true, true));
    }
    assert_eq!(device.after(0), with_base(CALL_ONLY));
    let unread = |d: &Device| unread_missed_in(&d.state.lock().unwrap()).unwrap();
    assert_eq!(unread(&device), [missed.clone(), waiting.clone()].into());
    device.mark(false, &missed);
    device.after(0);
    assert_eq!(unread(&device), [waiting.clone()].into());
    device.mark(false, &waiting);
    device.after(0);
    assert!(unread(&device).is_empty());
}

#[test]
fn a_cold_boot_keeps_missed_calls_and_reads_from_every_client() {
    let mut d = Device::new();
    let (first, second) = (d.sms(1), d.sms(2));
    let (one, two) = (d.missed("one"), d.missed("two"));
    d.after(0);
    d.nas_read(&first);
    d.mark(false, &one);
    d.after(0);
    let since = d.handle().nas_missed(d.line().0, 0, 0).unwrap().0;
    assert_eq!(since.len(), 2);

    d.boot = "second boot".into();
    d.restart();
    // The modem lists both messages again under the new epoch.
    let copies = (d.sms(1), d.sms(2));
    assert_ne!(copies.0, first);
    d.after(0);
    assert_eq!(d.after(0), with_base(BOTH));
    // The NAS still sees both calls, with the same read state as the web page.
    assert_eq!(d.handle().nas_missed(d.line().0, 0, 0).unwrap().0, since);
    let mut page = serde_json::json!({"calls":[{"id":one},{"id":two}]});
    let unread = unread_missed_in(&d.state.lock().unwrap()).unwrap();
    assert!(unread.contains(&two) && !unread.contains(&one));
    annotate_missed_in(&d.state.lock().unwrap(), &mut page);
    assert_eq!(page["calls"][0]["read"], true);
    assert_eq!(page["calls"][1]["read"], false);
    // Reading the first record on the NAS reaches the copy shown by the light,
    // and a read of the copy in a browser reaches the record kept by the NAS.
    d.mark(true, &copies.1);
    let query = |d: &Device, id: &str| {
        let mut s = d.state.lock().unwrap();
        let epoch = s.version.unwrap().0 as u64;
        let key = endpoint("nas", id);
        let body = serde_json::json!({"sms":{key.as_str():false},"calls":{two.as_str():true}});
        read_batch(&mut s, "nas", epoch, &body).unwrap()["sms"][&key] == true
    };
    assert!(query(&d, &second) && query(&d, &first));
    assert_eq!(d.after(0), [Color::Blue]);

    // A different card never inherits the first card's calls or reads.
    d.handle()
        .observe_line(LineObservation {
            backend: "second boot".into(),
            fingerprint: Some([9; 32]),
            status: LineStatus::Ready,
        })
        .unwrap();
    let line = d.handle().line_epoch().unwrap().0;
    assert!(d.handle().nas_missed(line, 0, 0).unwrap().0.is_empty());
    let snapshot = d.handle().indicator_snapshot().unwrap();
    assert!(snapshot.calls.is_empty() && snapshot.prior_sms.is_empty());
}
