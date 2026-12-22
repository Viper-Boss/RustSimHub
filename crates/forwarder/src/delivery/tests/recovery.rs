// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use rustsimhub_storage::IncomingSms;

struct Offline;

impl Connector for Offline {
    async fn connect(&mut self, _: &str, _: u16) -> Result<TcpStream> {
        Err(Error::Storage)
    }
}

#[tokio::test]
async fn offline_sms_stays_failed_while_new_sms_is_delivered_after_restart() {
    let mut server = Server::start(response("200 OK", b"{}")).await;
    let mut b = business(server.url());
    let reader = b.store.handle();
    let sender = HttpsSender::new(vec![server.certificate.clone()]).unwrap();
    let (_stop, cancel) = watch::channel(false);
    let outcome = sender
        .deliver(
            &b.claim,
            &mut Offline,
            &mut Current {
                q: &b.q,
                auth: &b.auth,
                reader: reader.clone(),
                revoke: None,
            },
            cancel.clone(),
        )
        .await;
    assert_eq!(
        outcome,
        DeliveryOutcome::NotSubmitted {
            reason: Failure::Connect
        }
    );
    b.q.finish_report(
        &b.binding,
        &b.claim,
        outcome.queue_state(),
        outcome.failure_reason(),
    )
    .unwrap();
    assert!(server.seen.lock().unwrap().is_empty());
    drop(b.q);

    reader
        .receive_sms(IncomingSms {
            line: b.claim.line,
            source: "new-source".into(),
            sender: "synthetic sender".into(),
            timestamp: "later".into(),
            text: "new synthetic SMS".into(),
            data: vec![],
        })
        .unwrap();
    let directory = b._directories[2].path();
    let mut queue = Queue::open_current(directory, &b.auth).unwrap();
    assert_eq!(queue.capture_current(&b.auth, &reader, 1).unwrap(), 1);
    let next = queue.claim_current(&b.auth, &reader, 1).unwrap().unwrap();
    assert_ne!(next.id, b.claim.id);
    let outcome = sender
        .deliver(
            &next,
            &mut route(&server),
            &mut Current {
                q: &queue,
                auth: &b.auth,
                reader: reader.clone(),
                revoke: None,
            },
            cancel,
        )
        .await;
    assert_eq!(outcome, DeliveryOutcome::Confirmed { status: 200 });
    queue
        .finish_report(
            &b.binding,
            &next,
            outcome.queue_state(),
            outcome.failure_reason(),
        )
        .unwrap();
    server.joined().await;
    assert_eq!(server.seen.lock().unwrap().len(), 1);
    drop(queue);
    let mut queue = Queue::open_current(directory, &b.auth).unwrap();
    assert_eq!(queue.capture_current(&b.auth, &reader, 1).unwrap(), 0);
    assert!(queue.claim_current(&b.auth, &reader, 1).unwrap().is_none());
    let receipts = queue.receipts(0, 32).unwrap();
    assert_eq!(receipts.len(), 2);
    for (id, expected) in [(&b.claim.id, State::Failed), (&next.id, State::Confirmed)] {
        let receipt = receipts.iter().find(|r| &r.id == id).unwrap();
        assert_eq!(receipt.state, expected);
        assert_eq!(
            queue.sms_delivery(&receipt.message_id).unwrap(),
            (expected == State::Confirmed, false)
        );
    }
}
