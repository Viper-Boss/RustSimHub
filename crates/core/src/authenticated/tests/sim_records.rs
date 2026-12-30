// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use rustsimhub_storage::{LineObservation, LineStatus, SendContext};
use rustsimhub_wire::SimRecord;
use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
const MODEM: &str = "/org/freedesktop/ModemManager1/Modem/0";
const ORIGINAL: &str = "/org/freedesktop/ModemManager1/SMS/0001";
const COPY: &str = "/org/freedesktop/ModemManager1/SMS/99";
#[derive(Default)]
struct State {
    created: bool,
    stored: bool,
    removed: bool,
}
struct Mailbox(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.ModemManager1.Modem.Messaging")]
impl Mailbox {
    #[zbus(property)]
    fn default_storage(&self) -> u32 {
        2
    }
    fn list(&self) -> Vec<OwnedObjectPath> {
        let s = self.0.lock().unwrap();
        let mut paths = vec![];
        if !s.removed {
            paths.push(ORIGINAL.try_into().unwrap())
        }
        if s.created {
            paths.push(COPY.try_into().unwrap())
        }
        paths
    }
    fn create(&self, properties: HashMap<String, OwnedValue>) -> OwnedObjectPath {
        assert_eq!(<&str>::try_from(&properties["text"]).unwrap(), "draft");
        self.0.lock().unwrap().created = true;
        COPY.try_into().unwrap()
    }
    fn delete(&self, path: OwnedObjectPath) {
        assert_eq!(path.as_str(), ORIGINAL);
        self.0.lock().unwrap().removed = true;
    }
}
struct Draft(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.ModemManager1.Sms")]
impl Draft {
    fn store(&self, storage: u32) {
        assert_eq!(storage, 1);
        self.0.lock().unwrap().stored = true
    }
    #[zbus(property)]
    fn storage(&self) -> u32 {
        u32::from(self.0.lock().unwrap().stored)
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        1
    }
    #[zbus(property)]
    fn pdu_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn text(&self) -> &str {
        "draft"
    }
    #[zbus(property)]
    fn number(&self) -> &str {
        "12345"
    }
    #[zbus(property)]
    fn timestamp(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn data(&self) -> Vec<u8> {
        vec![]
    }
}
#[tokio::test]
async fn sim_records_require_owner_and_current_revision_without_sending() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let (auth, token, reader) = device_badge::session(&store, i.path());
    let state = Arc::new(Mutex::new(State::default()));
    let (server, client, _) = crate::observer::checks::peers().await;
    crate::observer::checks::remove_messaging(&server).await;
    server
        .object_server()
        .at(MODEM, Mailbox(state.clone()))
        .await
        .unwrap();
    server
        .object_server()
        .at(COPY, Draft(state.clone()))
        .await
        .unwrap();
    let view = store
        .handle()
        .observe_line(LineObservation {
            backend: "fake".into(),
            fingerprint: Some([7; 32]),
            status: LineStatus::Ready,
        })
        .unwrap();
    let (b, _watcher) = crate::observer::test_binding(
        client,
        SendContext {
            line: view.line,
            backend: "fake".into(),
            owner: ":1.20".into(),
            modem: MODEM.into(),
            fingerprint: [7; 32],
        },
    )
    .await;
    let (_tx, rx) = tokio::sync::watch::channel(Some(b));
    let providers = Providers {
        sim_records: Some(crate::sim_retention::Reader::new(rx)),
        ..Default::default()
    };
    let call = |token: &str, line: u64, request| {
        round_trip_with_providers(
            AuthCommand::SimRecords {
                token: token.into(),
                line,
                contacts: false,
                request,
            },
            auth.clone(),
            providers.clone(),
        )
    };
    let line = view.line.0;
    let list = || SimRecord::List { offset: 0 };
    assert_eq!(call(&reader, line, list()).await["error"], "denied");
    assert_eq!(call(&token, line + 1, list()).await["error"], "denied");
    let rows = call(&token, line, list()).await;
    assert_eq!(rows["storage"], 2);
    let revision = rows["rows"][0]["revision"].as_str().unwrap().to_owned();
    let delete = |revision| SimRecord::Delete { index: 1, revision };
    assert!(call(&token, line, delete("0".repeat(64)))
        .await
        .get("error")
        .is_some());
    assert_eq!(
        call(&reader, line, delete(revision.clone())).await["error"],
        "denied"
    );
    let edit = SimRecord::Edit {
        index: 1,
        revision: revision.clone(),
        number: "12345".into(),
        text: "draft".into(),
    };
    assert_eq!(call(&token, line, edit).await["saved_copy"], true);
    assert!(state.lock().unwrap().stored);
    assert!(!state.lock().unwrap().removed);
    assert_eq!(call(&token, line, delete(revision)).await["ok"], true);
    assert!(state.lock().unwrap().removed);
}
