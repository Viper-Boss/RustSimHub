// SPDX-License-Identifier: AGPL-3.0-only
//! Actual Auth/Store integration for Core, not a caller-supplied Owner flag.
//! Wire handlers and the service/worker channel are intentionally separate.
use crate::*;
use rustsimhub_auth::Auth;
use rustsimhub_policy::{allows, Kind, Principal, Scope};
use rustsimhub_storage::{Handle, LineStatus};

fn binding(auth: &Auth, owner: &Principal) -> Result<Binding> {
    if owner.kind != Kind::Owner
        || !owner.active
        || !allows(owner.scopes, Scope::SmsRead)
        || !allows(owner.scopes, Scope::SystemManage)
    {
        return Err(Error::Forbidden);
    }
    let b = Binding {
        device_key: auth.public_key(),
        realm: auth.durable_realm().map_err(|_| Error::Forbidden)?,
        owner_key: owner.public_key,
        owner_generation: owner.generation,
    };
    b.validate()?;
    Ok(b)
}
impl Binding {
    /// The current console Owner session authorizes forwarding. This does not
    /// refresh the session or grant authority for other management operations.
    pub fn from_owner(auth: &mut Auth, token: &str) -> Result<Self> {
        let owner = auth
            .authorize(token, Scope::SystemManage)
            .map_err(|_| Error::Forbidden)?;
        binding(auth, &owner)
    }
    /// No dependence on the short-lived browser bearer after explicit consent,
    /// but every capture/attempt still checks the current durable Owner.
    pub fn check_current(&self, auth: &Auth) -> Result<()> {
        let owner = auth
            .current_principal(self.owner_key)
            .map_err(|_| Error::Forbidden)?;
        if &binding(auth, &owner)? != self {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
impl Queue {
    pub fn probe_owner(
        &mut self,
        auth: &mut Auth,
        reader: &Handle,
        token: &str,
        generation: u64,
        request_id: &str,
        target_id: &str,
    ) -> Result<Receipt> {
        let binding = Binding::from_owner(auth, token)?;
        self.require_binding(&binding)?;
        self.begin_probe(&binding, generation, request_id, target_id)?;
        match self.test_owner(auth, reader, token, generation, request_id, target_id) {
            Ok(receipt) => Ok(receipt),
            Err(error) => {
                self.end_probe(request_id)?;
                Err(error)
            }
        }
    }
    pub fn test_owner(
        &mut self,
        auth: &mut Auth,
        reader: &Handle,
        token: &str,
        generation: u64,
        request_id: &str,
        target_id: &str,
    ) -> Result<Receipt> {
        let binding = Binding::from_owner(auth, token)?;
        self.require_binding(&binding)?;
        if reader
            .inbox_event_head()
            .map_err(|_| Error::Storage)?
            .db_epoch
            != binding.realm
        {
            return Err(Error::Stale);
        }
        let live = reader.line_status().map_err(|_| Error::Storage)?;
        if live.status != LineStatus::Ready {
            return Err(Error::Stale);
        }
        if Binding::from_owner(auth, token)? != binding {
            return Err(Error::Forbidden);
        }
        self.enqueue_test(&binding, generation, request_id, target_id, live.line)
    }
    /// Owner's master switch never needs credentials returned to the browser.
    /// All targets/rules remain inside the private Core-owned database.
    pub fn set_enabled_owner(
        &mut self,
        auth: &mut Auth,
        reader: &Handle,
        token: &str,
        expected: u64,
        request_id: &str,
        enabled: bool,
    ) -> Result<u64> {
        let b = Binding::from_owner(auth, token)?;
        self.require_binding(&b)?;
        let policy = self.policy_with_enabled(enabled)?;
        self.configure_owner(auth, reader, token, expected, request_id, policy)
    }
    pub fn configure_owner(
        &mut self,
        auth: &mut Auth,
        reader: &Handle,
        token: &str,
        expected: u64,
        request_id: &str,
        policy: Policy,
    ) -> Result<u64> {
        let b = Binding::from_owner(auth, token)?;
        if &b != self.binding() {
            return Err(Error::Forbidden);
        }
        let head = reader.inbox_event_head().map_err(|_| Error::Storage)?;
        if Binding::from_owner(auth, token)? != b {
            return Err(Error::Forbidden);
        }
        let call_head = if policy.enabled && policy.rules.iter().any(|r| r.share.is_call()) {
            auth.authorize(token, Scope::CallsRead)
                .map_err(|_| Error::Forbidden)?;
            Some(
                reader
                    .call_notification_head()
                    .map_err(|_| Error::Storage)?,
            )
        } else {
            None
        };
        self.configure_heads(&b, expected, request_id, policy, (head, call_head))
    }
    pub fn capture_current(
        &mut self,
        auth: &Auth,
        reader: &Handle,
        generation: u64,
    ) -> Result<usize> {
        let b = self.binding().clone();
        b.check_current(auth)?;
        let count = self.capture(&b, generation, reader)?;
        b.check_current(auth)?;
        Ok(count)
    }
    pub fn claim_current(
        &mut self,
        auth: &Auth,
        reader: &Handle,
        generation: u64,
    ) -> Result<Option<Claim>> {
        let b = self.binding().clone();
        b.check_current(auth)?;
        let claim = self.claim_with_live_line(&b, generation, || {
            if reader
                .inbox_event_head()
                .map_err(|_| Error::Storage)?
                .db_epoch
                != b.realm
            {
                return Err(Error::Stale);
            }
            let live = reader.line_status().map_err(|_| Error::Storage)?;
            if live.status != LineStatus::Ready {
                return Err(Error::Stale);
            }
            Ok(live.line)
        })?;
        if let Some(claim) = claim.as_ref() {
            if let Err(error) = self.check_current_claim(auth, reader, claim) {
                // A fenced-out reservation is ambiguous, never automatically
                // returned to the queue, even if no network bytes were written.
                let _ = self.finish(&b, claim, State::Unknown);
                return Err(error);
            }
        }
        Ok(claim)
    }
    /// The worker MUST call this via its Core IPC before any application write;
    /// a locally cached Binding or boolean cannot stand in for this result.
    pub fn issues_current(&self, auth: &Auth) -> Result<Vec<crate::queue::Issue>> {
        self.binding().check_current(auth)?;
        self.issues()
    }
    pub fn notice_targets_current(&self, auth: &Auth) -> Result<(bool, Vec<(String, String)>)> {
        self.binding().check_current(auth)?;
        self.notice_targets(self.binding())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_notice_current(
        &mut self,
        auth: &Auth,
        request_id: &str,
        dedup_key: &str,
        target_id: &str,
        line: rustsimhub_domain::LineEpoch,
        title: &str,
        text: &str,
        event: &str,
    ) -> Result<Receipt> {
        let binding = self.binding().clone();
        binding.check_current(auth)?;
        self.enqueue_notice(
            &binding, request_id, dedup_key, target_id, line, title, text, event,
        )
    }
    pub fn cancel_queued_notices_current(&mut self, auth: &Auth, prefix: &str) -> Result<usize> {
        self.cancel_notice_prefixes_current(auth, prefix, None)
    }
    pub fn cancel_notice_prefixes_current(
        &mut self,
        auth: &Auth,
        prefix: &str,
        other: Option<&str>,
    ) -> Result<usize> {
        let binding = self.current_binding(auth)?;
        self.cancel_notice_prefixes(&binding, prefix, other)
    }
    pub fn check_current_claim(&self, auth: &Auth, reader: &Handle, claim: &Claim) -> Result<()> {
        self.binding().check_current(auth)?;
        if reader
            .inbox_event_head()
            .map_err(|_| Error::Storage)?
            .db_epoch
            != self.binding().realm
        {
            return Err(Error::Stale);
        }
        let live = reader.line_status().map_err(|_| Error::Storage)?;
        if live.status != LineStatus::Ready {
            return Err(Error::Stale);
        }
        self.check_claim(self.binding(), claim, live.line)?;
        self.binding().check_current(auth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rustsimhub_auth::{Identity, Token};
    use rustsimhub_storage::{IncomingSms, LineObservation, Store};
    use std::{fs, os::unix::fs::PermissionsExt};
    use tempfile::TempDir;
    use uuid::Uuid;
    fn directory() -> TempDir {
        let d = TempDir::new().unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
        d
    }
    fn owner(auth: &mut Auth, key: &SigningKey) -> Token {
        let c = auth
            .bootstrap_challenge(key.verifying_key().to_bytes())
            .unwrap();
        auth.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
            .unwrap();
        let c = auth
            .login_challenge(key.verifying_key().to_bytes())
            .unwrap();
        auth.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
            .unwrap()
    }
    fn policy() -> Policy {
        let target = Uuid::new_v4().to_string();
        Policy {
            enabled: true,
            targets: vec![Target {
                id: target.clone(),
                destination: Destination::Webhook {
                    url: Secret::new("https://example.invalid/synthetic".into()),
                    bearer: None,
                },
            }],
            rules: vec![Rule {
                id: Uuid::new_v4().to_string(),
                targets: vec![target],
                sender_equals: None,
                body_contains: None,
                line: None,
                share: Share::Notice,
                conditions: None,
            }],
        }
    }
    #[test]
    fn actual_signed_owner_configures_while_even_privileged_paired_client_cannot() {
        let business = directory();
        let s = Store::open(business.path()).unwrap();
        let identity = directory();
        let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), s.handle()).unwrap();
        let owner_token = owner(&mut auth, &SigningKey::from_bytes(&[81; 32]));
        let b = Binding::from_owner(&mut auth, owner_token.expose()).unwrap();
        let outbox = directory();
        let mut q = Queue::open(outbox.path(), b).unwrap();
        assert!(q
            .configure_owner(
                &mut auth,
                &s.handle(),
                "invalid",
                0,
                &Uuid::new_v4().to_string(),
                policy()
            )
            .is_err());
        assert_eq!(q.status().unwrap().generation, 0);
        let client = SigningKey::from_bytes(&[82; 32]);
        let scopes = [Scope::SmsRead, Scope::SystemManage, Scope::ClientsManage];
        auth.open_pairing(owner_token.expose()).unwrap();
        let c = auth
            .pairing_challenge(client.verifying_key().to_bytes(), Kind::Client, &scopes)
            .unwrap();
        let pair = auth
            .pairing_finish(&c.id, &client.sign(&c.transcript).to_bytes())
            .unwrap();
        auth.approve(
            owner_token.expose(),
            &pair,
            client.verifying_key().to_bytes(),
            Kind::Client,
            &scopes,
        )
        .unwrap();
        let c = auth
            .login_challenge(client.verifying_key().to_bytes())
            .unwrap();
        let token = auth
            .login_finish(&c.id, &client.sign(&c.transcript).to_bytes())
            .unwrap();
        assert!(q
            .configure_owner(
                &mut auth,
                &s.handle(),
                token.expose(),
                0,
                &Uuid::new_v4().to_string(),
                policy()
            )
            .is_err());
        assert_eq!(q.status().unwrap().generation, 0);
        assert_eq!(
            q.configure_owner(
                &mut auth,
                &s.handle(),
                owner_token.expose(),
                0,
                &Uuid::new_v4().to_string(),
                policy()
            )
            .unwrap(),
            1
        );
    }
    #[test]
    fn actual_owner_revocation_and_request_tampering_fence_reserved_payload() {
        let business = directory();
        let s = Store::open(business.path()).unwrap();
        let h = s.handle();
        let identity = directory();
        let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), h.clone()).unwrap();
        let key = SigningKey::from_bytes(&[83; 32]);
        let token = owner(&mut auth, &key);
        let line = h
            .observe_line(LineObservation {
                backend: "synthetic-modem".into(),
                fingerprint: Some([7; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let b = Binding::from_owner(&mut auth, token.expose()).unwrap();
        let outbox = directory();
        let mut q = Queue::open(outbox.path(), b).unwrap();
        q.configure_owner(
            &mut auth,
            &h,
            token.expose(),
            0,
            &Uuid::new_v4().to_string(),
            policy(),
        )
        .unwrap();
        h.receive_sms(IncomingSms {
            line,
            source: "synthetic-source".into(),
            sender: "synthetic sender".into(),
            timestamp: "synthetic time".into(),
            text: "synthetic private text".into(),
            data: vec![],
        })
        .unwrap();
        assert_eq!(q.capture_current(&auth, &h, 1).unwrap(), 1);
        let mut claim = q.claim_current(&auth, &h, 1).unwrap().unwrap();
        q.check_current_claim(&auth, &h, &claim).unwrap();
        let original = serde_json::to_string(&claim.request).unwrap();
        crate::model::test_https_mut(&mut claim.request).body =
            Secret::new("changed request".into());
        assert!(q.check_current_claim(&auth, &h, &claim).is_err());
        claim.request = serde_json::from_str(&original).unwrap();
        q.check_current_claim(&auth, &h, &claim).unwrap();
        // Emulate an offline Owner revocation in the real durable authority,
        // not an in-memory boolean. No target device or real SMS is involved.
        let db = rusqlite::Connection::open(business.path().join("store.sqlite3")).unwrap();
        db.execute(
            "UPDATE principals SET active=0,generation=generation+1 WHERE kind='owner'",
            [],
        )
        .unwrap();
        assert!(q.check_current_claim(&auth, &h, &claim).is_err());
        assert!(q.capture_current(&auth, &h, 1).is_err());
        db.execute("UPDATE principals SET active=1 WHERE kind='owner'", [])
            .unwrap();
        assert!(
            q.binding().check_current(&auth).is_err(),
            "re-enabling a principal does not restore its old generation"
        );
    }
    #[test]
    fn actual_sim_change_fences_an_otherwise_valid_claim() {
        let business = directory();
        let s = Store::open(business.path()).unwrap();
        let h = s.handle();
        let identity = directory();
        let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), h.clone()).unwrap();
        let token = owner(&mut auth, &SigningKey::from_bytes(&[84; 32]));
        let line = h
            .observe_line(LineObservation {
                backend: "synthetic-modem".into(),
                fingerprint: Some([8; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let b = Binding::from_owner(&mut auth, token.expose()).unwrap();
        let outbox = directory();
        let mut q = Queue::open(outbox.path(), b).unwrap();
        q.configure_owner(
            &mut auth,
            &h,
            token.expose(),
            0,
            &Uuid::new_v4().to_string(),
            policy(),
        )
        .unwrap();
        h.receive_sms(IncomingSms {
            line,
            source: "synthetic-source".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic".into(),
            text: "synthetic".into(),
            data: vec![],
        })
        .unwrap();
        q.capture_current(&auth, &h, 1).unwrap();
        let claim = q.claim_current(&auth, &h, 1).unwrap().unwrap();
        q.check_current_claim(&auth, &h, &claim).unwrap();
        let other_directory = directory();
        let other = Store::open(other_directory.path()).unwrap();
        other
            .handle()
            .observe_line(LineObservation {
                backend: "other synthetic modem".into(),
                fingerprint: Some([8; 32]),
                status: LineStatus::Ready,
            })
            .unwrap();
        assert!(matches!(
            q.check_current_claim(&auth, &other.handle(), &claim),
            Err(Error::Stale)
        ));
        assert!(matches!(
            q.claim_current(&auth, &other.handle(), 1),
            Err(Error::Stale)
        ));
        let next = h
            .observe_line(LineObservation {
                backend: "synthetic-modem".into(),
                fingerprint: Some([9; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        assert_ne!(line, next);
        q.binding().check_current(&auth).unwrap();
        assert!(matches!(
            q.check_current_claim(&auth, &h, &claim),
            Err(Error::Stale)
        ));
    }

    #[test]
    fn four_call_results_do_not_cross_sms_or_replay_on_restart_or_reenable() {
        use rustsimhub_domain::CallAction;
        use rustsimhub_storage::{CallObservation, CallRequest, SendContext};
        let business = directory();
        let store = Store::open(business.path()).unwrap();
        let h = store.handle();
        let identity = directory();
        let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), h.clone()).unwrap();
        let token = owner(&mut auth, &SigningKey::from_bytes(&[85; 32]));
        let b = Binding::from_owner(&mut auth, token.expose()).unwrap();
        let principal = auth.current_principal(b.owner_key).unwrap();
        let outbox = directory();
        let mut q = Queue::open(outbox.path(), b.clone()).unwrap();
        let line = h
            .observe_line(LineObservation {
                backend: "calls".into(),
                fingerprint: Some([9; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let ctx = SendContext {
            line,
            backend: "calls".into(),
            owner: ":1.20".into(),
            modem: "/org/freedesktop/ModemManager1/Modem/0".into(),
            fingerprint: [9; 32],
        };
        let observe = |source: &str, direction, state| {
            h.observe_call(
                ctx.clone(),
                CallObservation {
                    source: source.into(),
                    number: "+12025550129".into(),
                    direction,
                    state,
                    reason: 0,
                },
                || true,
            )
            .unwrap()
        };
        observe("before", 1, 3);
        observe("before", 1, 7);
        let mut combined = policy();
        let kinds = [
            Share::MissedCall,
            Share::AnsweredCall,
            Share::RejectedCall,
            Share::OutgoingCall,
        ];
        for share in kinds {
            let mut r = combined.rules[0].clone();
            r.id = Uuid::new_v4().to_string();
            r.share = share;
            combined.rules.push(r);
        }
        let request_id = Uuid::new_v4().to_string();
        q.configure_owner(&mut auth, &h, token.expose(), 0, &request_id, combined)
            .unwrap();
        assert!(!q.has_pending_work(&h).unwrap());
        observe("missed", 1, 3);
        observe("answered", 1, 3);
        observe("answered", 1, 4);
        let reject = observe("rejected", 1, 3);
        let op = h
            .prepare_call(
                CallRequest {
                    idempotency_key: "reject".into(),
                    line,
                    action: CallAction::Hangup,
                    call_id: Some(reject.id.clone()),
                    payload: String::new(),
                },
                principal.clone(),
                ctx.clone(),
                || true,
            )
            .unwrap();
        h.begin_call(op.id.clone(), principal.clone(), ctx.clone(), || true)
            .unwrap();
        h.permit_call(
            op.id.clone(),
            principal.clone(),
            ctx.clone(),
            reject.id,
            ("/org/freedesktop/ModemManager1/Call/1".into(), 1),
            || true,
        )
        .unwrap();
        h.confirm_call(op.id, principal, ctx.clone(), || true)
            .unwrap();
        observe("outgoing", 2, 1);
        assert_eq!(q.capture_current(&auth, &h, 1).unwrap(), 0);
        for (name, direction) in [
            ("missed", 1),
            ("answered", 1),
            ("rejected", 1),
            ("outgoing", 2),
        ] {
            observe(name, direction, 7);
            observe(name, direction, 7);
        }
        assert!(q.has_pending_work(&h).unwrap());
        h.receive_sms(IncomingSms {
            line,
            source: "one-sms".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic".into(),
            text: "未接来电".into(),
            data: vec![],
        })
        .unwrap();
        assert_eq!(q.capture_current(&auth, &h, 1).unwrap(), 5);
        drop(q);
        let mut q = Queue::open(outbox.path(), b.clone()).unwrap();
        assert_eq!(q.capture_current(&auth, &h, 1).unwrap(), 0);
        let receipts = q.recent_receipts(None, 10).unwrap();
        assert_eq!(receipts.len(), 5);
        assert!(!serde_json::to_string(&receipts)
            .unwrap()
            .contains("12025550129"));
        for event in [
            "missed_call",
            "answered_call",
            "rejected_call",
            "outgoing_call",
            "sms_received",
        ] {
            let claim = q.claim_current(&auth, &h, 1).unwrap().unwrap();
            let body: serde_json::Value =
                serde_json::from_str(claim.https_request().unwrap().body.expose()).unwrap();
            assert_eq!(body["event"], event);
            let sms = event == "sms_received";
            assert_eq!(body["number"].as_str(), (!sms).then_some("+12025550129"));
            q.finish(&b, &claim, State::Confirmed).unwrap();
            let filter = LogFilter {
                kind: Some(if sms { "sms" } else { event }.into()),
                ..Default::default()
            };
            let page = q.log_page(filter, None, 10).unwrap();
            assert_eq!(page.records.len(), 1);
            assert_eq!(
                page.records[0].receipt.call_kind.as_deref(),
                (!sms).then_some(event)
            );
        }
        assert!(q.claim_current(&auth, &h, 1).unwrap().is_none());
        q.set_enabled_owner(
            &mut auth,
            &h,
            token.expose(),
            1,
            &Uuid::new_v4().to_string(),
            false,
        )
        .unwrap();
        observe("disabled", 1, 3);
        observe("disabled", 1, 7);
        q.set_enabled_owner(
            &mut auth,
            &h,
            token.expose(),
            2,
            &Uuid::new_v4().to_string(),
            true,
        )
        .unwrap();
        assert_eq!(q.capture_current(&auth, &h, 3).unwrap(), 0);
        let mut outgoing = policy();
        outgoing.rules[0].share = Share::OutgoingCall;
        q.configure_owner(
            &mut auth,
            &h,
            token.expose(),
            3,
            &Uuid::new_v4().to_string(),
            outgoing,
        )
        .unwrap();
        assert!(!q.has_pending_work(&h).unwrap());
        h.receive_sms(IncomingSms {
            line,
            source: "irrelevant-sms".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic".into(),
            text: "call only".into(),
            data: vec![],
        })
        .unwrap();
        assert!(!q.has_pending_work(&h).unwrap());
        observe("not-selected", 1, 3);
        observe("not-selected", 1, 7);
        observe("selected", 2, 1);
        observe("selected", 2, 7);
        assert!(q.has_pending_work(&h).unwrap());
        assert_eq!(q.capture_current(&auth, &h, 4).unwrap(), 1);
        let claim = q.claim_current(&auth, &h, 4).unwrap().unwrap();
        assert!(q.has_pending_work(&h).unwrap());
        assert!(claim
            .https_request()
            .unwrap()
            .body
            .expose()
            .contains("outgoing_call"));
    }
}
