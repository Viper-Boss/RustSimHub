// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn observe(h: &Handle, key: u8) -> LineEpoch {
    h.observe_line(LineObservation {
        backend: "search-fixture".into(),
        fingerprint: Some([key; 32]),
        status: LineStatus::Ready,
    })
    .unwrap()
    .line
}

fn add(h: &Handle, sender: &str, text: &str) -> String {
    let source = Uuid::new_v4().to_string();
    h.receive_sms(IncomingSms {
        line: h.line_epoch().unwrap(),
        source: format!("private-source-{source}"),
        timestamp: "2026-01-02".into(),
        text: text.into(),
        sender: sender.into(),
        data: if text.is_empty() {
            vec![42; 4096]
        } else {
            vec![]
        },
    })
    .unwrap()
    .id
}

fn query(term: &str) -> SmsQuery {
    SmsQuery {
        term: term.into(),
        field: SmsField::Any,
        current_line: None,
        before: None,
        visibility_seq: None,
    }
}

fn continuation(mut q: SmsQuery, page: &SmsSearchPage) -> SmsQuery {
    q.before = Some(page.cursor.clone());
    q.visibility_seq = Some(page.visibility_seq.clone());
    q
}

#[test]
fn sms_search_long_unicode_literal_excerpt_binary_and_redaction() {
    let d = crate::tests::directory();
    let store = Store::open(d.path()).unwrap();
    let h = store.handle();
    observe(&h, 1);
    let text = format!(
        "private prefix {}İstanbul支付90%_💬'{}",
        "保密".repeat(112),
        "x".repeat(300)
    );
    let id = add(&h, "Service", &text);
    let binary = add(&h, "Service", "");
    add(&h, "Other", "支付903%");
    let before = h.inbox_event_head().unwrap();
    let page = h.sms_search(query("STANBUL支付90%_💬'")).unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, id);
    let snippet = &page.messages[0].display.as_ref().unwrap().preview;
    assert!(
        snippet.starts_with('…')
            && snippet.ends_with('…')
            && snippet.contains("İstanbul支付90%_💬'")
    );
    assert!(snippet.chars().count() <= 98);
    assert!(h.sms_search(query("'%_")).unwrap().messages.is_empty());
    let page = h.sms_search(query("service")).unwrap();
    assert_eq!(page.messages.len(), 2);
    assert!(page.messages[0].binary);
    assert_eq!(page.messages[0].id, binary);
    let response = serde_json::to_string(&page).unwrap();
    for restricted in [
        "private-source",
        "sim_fingerprint",
        "42,42",
        "content_hash",
        "search-fixture",
    ] {
        assert!(!response.contains(restricted));
    }
    assert_eq!(before.seq, h.inbox_event_head().unwrap().seq);
    assert_eq!(h.sms_detail(id).unwrap().text, text);
    assert!(matches!(h.sms_search(query(" ")), Err(Error::InvalidInput)));
}

#[test]
fn sms_search_scans_past_sparse_windows_in_order_without_skipping_rows_or_adding_new_arrivals() {
    let d = crate::tests::directory();
    let store = Store::open(d.path()).unwrap();
    let h = store.handle();
    observe(&h, 1);
    let mut expected: Vec<_> = (0..RESULTS + 3)
        .map(|i| add(&h, "alpha", &format!("payload {i}")))
        .collect();
    expected.reverse();
    for i in 0..SCAN {
        add(&h, "beta", &format!("other {i}"));
    }
    let q = query("payload");
    let first = h.sms_search(q.clone()).unwrap();
    assert!(first.messages.is_empty() && first.has_more);
    add(&h, "gamma", "payload from the future");
    let second = h.sms_search(continuation(q.clone(), &first)).unwrap();
    assert_eq!(second.messages.len(), RESULTS);
    assert!(second.has_more);
    let third = h.sms_search(continuation(q, &second)).unwrap();
    assert!(!third.has_more);
    let ids: Vec<_> = second
        .messages
        .into_iter()
        .chain(third.messages)
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, expected);
}

#[test]
fn sms_search_never_reuses_deleted_or_restored_pages_or_a_foreign_realm() {
    let d = crate::tests::directory();
    let store = Store::open(d.path()).unwrap();
    let h = store.handle();
    let owner = h.bootstrap_owner([97; 32]).unwrap();
    observe(&h, 1);
    let id = add(&h, "alpha", "payload");
    let q = query("alpha");
    let page = h.sms_search(q.clone()).unwrap();
    let next = continuation(q.clone(), &page);
    let mut foreign = next.clone();
    foreign.before.as_mut().unwrap().db_epoch = Uuid::new_v4().to_string();
    assert!(matches!(h.sms_search(foreign), Err(Error::ResyncRequired)));
    h.set_sms_deleted(owner.clone(), id.clone(), true).unwrap();
    assert!(h.sms_search(q.clone()).unwrap().messages.is_empty());
    h.set_sms_deleted(owner, id, false).unwrap();
    assert_eq!(h.sms_search(q).unwrap().messages.len(), 1);
    assert!(matches!(h.sms_search(next), Err(Error::ResyncRequired)));
}

#[test]
fn sms_search_card_filter_rejects_swaps_and_matches_reinsertions_without_suffix_aliases() {
    let d = crate::tests::directory();
    let store = Store::open(d.path()).unwrap();
    let h = store.handle();
    let line = observe(&h, 1);
    let first = add(&h, "1234", "first");
    add(&h, "01234", "1234");
    let mut q = query("1234");
    q.field = SmsField::Body;
    assert_eq!(h.sms_search(q.clone()).unwrap().messages.len(), 1);
    q.field = SmsField::Sender;
    assert_eq!(h.sms_search(q.clone()).unwrap().messages.len(), 2);
    q.field = SmsField::ExactSender;
    q.current_line = Some(line);
    let page = h.sms_search(q.clone()).unwrap();
    assert_eq!(page.messages.len(), 1);
    observe(&h, 2);
    add(&h, "1234", "second");
    assert!(matches!(
        h.sms_search(continuation(q.clone(), &page)),
        Err(Error::StaleLine)
    ));
    q.current_line = Some(observe(&h, 1));
    let page = h.sms_search(q.clone()).unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, first);
    q.current_line = None;
    assert_eq!(h.sms_search(q).unwrap().messages.len(), 2);
}
