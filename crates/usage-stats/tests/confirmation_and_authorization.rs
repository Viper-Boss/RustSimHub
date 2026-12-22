// SPDX-License-Identifier: AGPL-3.0-only
//! Policy-gated confirmation, depth/reorg downgrade+recovery, long-term grant lifecycle,
//! concurrent revocation, cross-process reload, and Path A conflict guard tests.
use rustsimhub_usage_stats::{
    authorization::{AuthError, LongTermAuthPolicy, LongTermGrant, UnapprovedLongTermPolicy},
    check_in::{AttemptBudget, CheckInMachine, CheckInStore, CheckInTransport, StatisticsLease},
    confirmation::{
        evaluate_confirmation, ChainEvidence, ConfirmationDecision, ConfirmationPolicy,
        ConfirmationReason, EvidenceKind, InclusionProof, UnapprovedConfirmationPolicy,
    },
    conflict::{
        check_reporting_conflict, ConflictError, IndependentCheckinDetector,
        StandaloneCheckinStatus, UnknownDetector,
    },
    protocol::{
        CheckInIntent, Clock, ClockError, DisclosureAcknowledgement, EnabledPolicy, OwnerConsent,
        StatsPublicKey, Window, RENEW_INTERVAL_SECS,
    },
    query::TransportError,
    store::{participation, PendingTransaction, StoreError, StoredState},
};
use std::sync::{Arc, Mutex};

const DIGEST: [u8; 32] = [0x42; 32];
const BLOCK_A: [u8; 32] = [0xA1; 32];
const BLOCK_B: [u8; 32] = [0xB2; 32];
const PERIOD: u64 = 100;
const BASE_TS: u64 = PERIOD * RENEW_INTERVAL_SECS;

struct TestPolicy {
    min_k: u64,
    reject_proof: bool,
    reorg_check: bool,
}

impl ConfirmationPolicy for TestPolicy {
    fn policy_id(&self) -> Option<&str> {
        Some("test-policy/v1")
    }
    fn min_confirmations(&self) -> Option<u64> {
        Some(self.min_k)
    }
    fn verify_inclusion(&self, _ev: &ChainEvidence) -> Result<(), ConfirmationReason> {
        if self.reject_proof {
            Err(ConfirmationReason::ProofRejected)
        } else {
            Ok(())
        }
    }
    fn supports_reorg_check(&self) -> bool {
        self.reorg_check
    }
}

struct TestGrantPolicy {
    max_ttl: u64,
    max_renewals: u64,
}

impl LongTermAuthPolicy for TestGrantPolicy {
    fn max_grant_ttl_secs(&self) -> Option<u64> {
        Some(self.max_ttl)
    }
    fn max_renewals(&self) -> Option<u64> {
        Some(self.max_renewals)
    }
}

struct MemStore {
    key: StatsPublicKey,
    state: Arc<Mutex<StoredState>>,
}

impl CheckInStore for MemStore {
    fn public_key(&self) -> StatsPublicKey {
        self.key
    }
    fn load(&self) -> Result<StoredState, StoreError> {
        Ok(self.state.lock().unwrap().clone())
    }
    fn save(&self, state: &StoredState) -> Result<(), StoreError> {
        state.validate()?;
        *self.state.lock().unwrap() = state.clone();
        Ok(())
    }
}

struct NoopTransport;
impl CheckInTransport for NoopTransport {
    fn acquire_statistics(
        &mut self,
        _: &StatisticsLease,
        _: &AttemptBudget,
    ) -> Result<(), TransportError> {
        Ok(())
    }
    fn release_statistics(&mut self, _: StatisticsLease) {}
    fn prepare(
        &mut self,
        _: &StatisticsLease,
        _: &CheckInIntent,
        _: &AttemptBudget,
    ) -> Result<[u8; 32], TransportError> {
        Ok(DIGEST)
    }
    fn submit(
        &mut self,
        _: &StatisticsLease,
        _: &CheckInIntent,
        _: [u8; 32],
        _: &AttemptBudget,
    ) -> Result<(), TransportError> {
        Ok(())
    }
    fn query(
        &mut self,
        _: &StatisticsLease,
        _: &CheckInIntent,
        _: [u8; 32],
        _: &AttemptBudget,
    ) -> Result<Vec<u8>, TransportError> {
        Err(TransportError::Unavailable)
    }
}

struct FixedClock(u64);
impl Clock for FixedClock {
    fn now_secs(&self) -> Result<u64, ClockError> {
        Ok(self.0)
    }
}

struct StaticDetector(StandaloneCheckinStatus);
impl IndependentCheckinDetector for StaticDetector {
    fn status(&self) -> StandaloneCheckinStatus {
        self.0
    }
}

fn proof() -> InclusionProof {
    InclusionProof {
        format: 1,
        scheme: "synthetic-merkle-v1".into(),
        bytes: vec![1, 2, 3, 4],
    }
}

fn included(height: u64, block_hash: [u8; 32], tip: u64, observed_at: u64) -> ChainEvidence {
    ChainEvidence {
        digest: DIGEST,
        kind: EvidenceKind::IncludedTransaction,
        height: Some(height),
        block_hash: Some(block_hash),
        tip_height: Some(tip),
        proof: Some(proof()),
        observed_at,
    }
}

fn binding() -> participation::Binding {
    participation::Binding {
        core_public_key: [7; 32],
        realm: "11111111-1111-4111-8111-111111111111".into(),
    }
}

fn owner(generation: u64) -> participation::Actor {
    participation::Actor {
        public_key: [9; 32],
        generation,
    }
}

fn enabled_snap(generation: u64) -> participation::Snapshot {
    participation::Snapshot {
        generation,
        enabled: true,
        disclosure_version: Some(1),
        disabled_generation: 0,
    }
}

#[test]
fn unapproved_default_policy_and_non_inclusion_evidence_never_confirm() {
    let ev = included(10, BLOCK_A, 20, BASE_TS + 10);
    assert!(matches!(
        evaluate_confirmation(DIGEST, None, Some(&ev), &UnapprovedConfirmationPolicy),
        ConfirmationDecision::Unknown {
            reason: ConfirmationReason::NoApprovedPolicy
        }
    ));

    let policy = TestPolicy {
        min_k: 6,
        reject_proof: false,
        reorg_check: true,
    };
    for kind in [
        EvidenceKind::RpcAcceptedOnly,
        EvidenceKind::SubscriptionPresentOnly,
    ] {
        let non_inc = ChainEvidence {
            digest: DIGEST,
            kind,
            height: None,
            block_hash: None,
            tip_height: None,
            proof: None,
            observed_at: BASE_TS + 10,
        };
        assert!(matches!(
            evaluate_confirmation(DIGEST, None, Some(&non_inc), &policy),
            ConfirmationDecision::Unknown {
                reason: ConfirmationReason::NotIncluded
            }
        ));
    }

    let mempool = ChainEvidence {
        digest: DIGEST,
        kind: EvidenceKind::MempoolOnly,
        height: None,
        block_hash: None,
        tip_height: None,
        proof: None,
        observed_at: BASE_TS + 10,
    };
    assert!(matches!(
        evaluate_confirmation(DIGEST, None, Some(&mempool), &policy),
        ConfirmationDecision::Pending {
            height: None,
            confirmations: 0
        }
    ));

    // Missing proof or rejected proof never confirms.
    let mut no_proof = ev.clone();
    no_proof.proof = None;
    assert!(matches!(
        evaluate_confirmation(DIGEST, None, Some(&no_proof), &policy),
        ConfirmationDecision::Unknown {
            reason: ConfirmationReason::ProofMissing
        }
    ));
    let bad_policy = TestPolicy {
        min_k: 6,
        reject_proof: true,
        reorg_check: true,
    };
    assert!(matches!(
        evaluate_confirmation(DIGEST, None, Some(&ev), &bad_policy),
        ConfirmationDecision::Unknown {
            reason: ConfirmationReason::ProofRejected
        }
    ));
}

#[test]
fn confirmation_depth_reorg_downgrade_and_same_digest_recovery_preserve_nonce() {
    let mut initial = StoredState::default();
    let idx = Window::Last24Hours.index();
    initial.windows[idx].period = Some(PERIOD);
    initial.windows[idx].pending = Some(PendingTransaction {
        digest: DIGEST,
        prepared_at: BASE_TS,
    });
    let shared = Arc::new(Mutex::new(initial));
    let mut machine = CheckInMachine::new(
        MemStore {
            key: StatsPublicKey::from_bytes([3; 32]),
            state: shared.clone(),
        },
        NoopTransport,
        FixedClock(BASE_TS + 5),
    );
    let enabled = EnabledPolicy::from_owner_consent(
        OwnerConsent::Granted,
        DisclosureAcknowledgement::Current,
    )
    .unwrap();
    machine.set_policy(enabled).unwrap();
    let policy = TestPolicy {
        min_k: 6,
        reject_proof: false,
        reorg_check: true,
    };

    // Depth < k stays Pending and keeps pending digest untouched.
    let shallow = included(100, BLOCK_A, 104, BASE_TS + 10);
    let d1 = machine
        .apply_confirmation_evidence(Window::Last24Hours, PERIOD, DIGEST, Some(&shallow), &policy)
        .unwrap();
    assert!(matches!(
        d1,
        ConfirmationDecision::Pending {
            height: Some(100),
            confirmations: 5
        }
    ));
    assert!(shared.lock().unwrap().windows[idx].pending.is_some());
    assert!(shared.lock().unwrap().windows[idx].last_success.is_none());

    // Depth >= k confirms and records receipt while clearing pending.
    let deep = included(100, BLOCK_A, 105, BASE_TS + 20);
    let d2 = machine
        .apply_confirmation_evidence(Window::Last24Hours, PERIOD, DIGEST, Some(&deep), &policy)
        .unwrap();
    assert!(matches!(d2, ConfirmationDecision::Confirmed { .. }));
    {
        let st = shared.lock().unwrap();
        assert!(st.windows[idx].pending.is_none());
        let saved = st.windows[idx].last_success.as_ref().unwrap();
        assert_eq!(saved.confirmation.as_ref().unwrap().confirmations, 6);
    }

    // Reorg (different block hash) downgrades and restores original pending digest.
    let forked = included(100, BLOCK_B, 106, BASE_TS + 30);
    let d3 = machine
        .apply_confirmation_evidence(Window::Last24Hours, PERIOD, DIGEST, Some(&forked), &policy)
        .unwrap();
    assert!(matches!(
        d3,
        ConfirmationDecision::DowngradedReorg {
            reason: ConfirmationReason::BlockHashMismatch,
            ..
        }
    ));
    {
        let st = shared.lock().unwrap();
        assert!(st.windows[idx].last_success.is_none());
        assert_eq!(st.windows[idx].pending.as_ref().unwrap().digest, DIGEST);
    }

    // Re-confirming the SAME original digest on the canonical branch succeeds.
    let recovered = included(101, BLOCK_B, 106, BASE_TS + 40);
    let d4 = machine
        .apply_confirmation_evidence(
            Window::Last24Hours,
            PERIOD,
            DIGEST,
            Some(&recovered),
            &policy,
        )
        .unwrap();
    assert!(matches!(d4, ConfirmationDecision::Confirmed { .. }));

    // Cancelling blocks any subsequent confirmation write.
    machine.cancellation().cancel();
    let late = included(101, BLOCK_B, 110, BASE_TS + 50);
    let d5 = machine
        .apply_confirmation_evidence(Window::Last24Hours, PERIOD, DIGEST, Some(&late), &policy)
        .unwrap();
    assert!(matches!(
        d5,
        ConfirmationDecision::Unknown {
            reason: ConfirmationReason::NoApprovedPolicy
        }
    ));
}

#[test]
fn long_term_grant_lifecycle_enforces_policy_expiry_owner_gen_reload_and_revocation() {
    let b = binding();
    let o = owner(1);
    let snap = enabled_snap(1);

    // Default unapproved policy refuses issuance.
    assert_eq!(
        LongTermGrant::issue(
            [1; 16],
            b.clone(),
            o.clone(),
            snap,
            1000,
            60,
            &UnapprovedLongTermPolicy,
        ),
        Err(AuthError::NoApprovedPolicy)
    );

    let policy = TestGrantPolicy {
        max_ttl: 3600,
        max_renewals: 2,
    };
    let mut grant =
        LongTermGrant::issue([1; 16], b.clone(), o.clone(), snap, 1000, 1800, &policy).unwrap();
    assert!(grant.authorize(&b, &o, snap, 1500, &policy).is_ok());
    assert_eq!(
        grant.authorize(&b, &o, snap, 2800, &policy),
        Err(AuthError::Expired)
    );
    assert_eq!(
        grant.authorize(&b, &owner(2), snap, 1500, &policy),
        Err(AuthError::OwnerGenerationChanged)
    );
    assert_eq!(
        grant.authorize(&b, &o, enabled_snap(2), 1500, &policy),
        Err(AuthError::ParticipationDisabled)
    );

    // Renewal advances revision and caps at max_renewals.
    grant.renew(&o, snap, 2000, 1800, &policy).unwrap();
    assert_eq!(grant.revision, 1);
    grant.renew(&o, snap, 3000, 1800, &policy).unwrap();
    assert_eq!(grant.revision, 2);
    assert_eq!(
        grant.renew(&o, snap, 3100, 600, &policy),
        Err(AuthError::Exhausted)
    );

    // Cross-process JSON round-trip preserves state identically.
    let bytes = grant.persist_json().unwrap();
    let mut restored = LongTermGrant::restore_json(&bytes).unwrap();
    assert_eq!(restored, grant);

    // Revocation trips Cancellation immediately and persists across reload.
    let shared = Arc::new(Mutex::new(StoredState::default()));
    let mut machine = CheckInMachine::new(
        MemStore {
            key: StatsPublicKey::from_bytes([4; 32]),
            state: shared,
        },
        NoopTransport,
        FixedClock(3200),
    );
    let enabled = EnabledPolicy::from_owner_consent(
        OwnerConsent::Granted,
        DisclosureAcknowledgement::Current,
    )
    .unwrap();
    machine.set_policy(enabled).unwrap();
    let cancel = machine.cancellation();
    restored.revoke(&o, 3200, &cancel).unwrap();
    assert_eq!(
        restored.authorize(&b, &o, snap, 3201, &policy),
        Err(AuthError::Revoked)
    );
    let reloaded = LongTermGrant::restore_json(&restored.persist_json().unwrap()).unwrap();
    assert_eq!(
        reloaded.authorize(&b, &o, snap, 3201, &policy),
        Err(AuthError::Revoked)
    );
    // Late confirmation attempt after concurrent revoke sees cancelled fence.
    let d = machine
        .apply_confirmation_evidence(
            Window::Last24Hours,
            PERIOD,
            DIGEST,
            Some(&included(10, BLOCK_A, 20, 3205)),
            &TestPolicy {
                min_k: 6,
                reject_proof: false,
                reorg_check: true,
            },
        )
        .unwrap();
    assert!(matches!(d, ConfirmationDecision::Unknown { .. }));
}

#[test]
fn path_a_conflict_guard_blocks_active_or_unknown_standalone_daemon() {
    assert_eq!(
        check_reporting_conflict(&UnknownDetector),
        Err(ConflictError::StandaloneUnknown)
    );
    assert_eq!(
        check_reporting_conflict(&StaticDetector(StandaloneCheckinStatus::Active)),
        Err(ConflictError::StandaloneActive)
    );
    assert!(check_reporting_conflict(&StaticDetector(StandaloneCheckinStatus::Absent)).is_ok());
}
