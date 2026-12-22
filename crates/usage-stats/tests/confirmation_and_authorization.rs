// SPDX-License-Identifier: AGPL-3.0-only
//! Policy-gated confirmation, depth/reorg downgrade+recovery, long-term grant lifecycle,
//! concurrent revocation, cross-process reload, and Path A conflict guard tests.
use rustsimhub_usage_stats::{
    authorization::{
        AuthError, LongTermAuthPolicy, LongTermGrant, UnapprovedLongTermPolicy,
        MAX_GRANT_JSON_BYTES, MAX_GRANT_LIFETIME_SECS,
    },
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
    store::{participation, LastSuccess, PendingTransaction, StoreError, StoredState},
};
use std::sync::{Arc, Barrier, Mutex};

const DIGEST: [u8; 32] = [0x42; 32];
const DIGEST_2: [u8; 32] = [0x55; 32];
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

fn granted() -> EnabledPolicy {
    EnabledPolicy::from_owner_consent(OwnerConsent::Granted, DisclosureAcknowledgement::Current)
        .unwrap()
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
        prepared_at: BASE_TS + 123,
    });
    let shared = Arc::new(Mutex::new(initial));
    let mut machine = CheckInMachine::new(
        MemStore {
            key: StatsPublicKey::from_bytes([3; 32]),
            state: shared.clone(),
        },
        NoopTransport,
        FixedClock(BASE_TS + 125),
    );
    machine.set_policy(granted()).unwrap();
    let policy = TestPolicy {
        min_k: 6,
        reject_proof: false,
        reorg_check: true,
    };

    let shallow = included(100, BLOCK_A, 104, BASE_TS + 150);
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

    let deep = included(100, BLOCK_A, 105, BASE_TS + 200);
    let d2 = machine
        .apply_confirmation_evidence(Window::Last24Hours, PERIOD, DIGEST, Some(&deep), &policy)
        .unwrap();
    assert!(matches!(d2, ConfirmationDecision::Confirmed { .. }));
    {
        let st = shared.lock().unwrap();
        assert!(st.windows[idx].pending.is_none());
        let saved = st.windows[idx].last_success.as_ref().unwrap();
        assert_eq!(saved.prepared_at, Some(BASE_TS + 123));
        assert_eq!(saved.confirmation.as_ref().unwrap().confirmations, 6);
    }

    // Reorg on the next day preserves original prepared_at from the confirmed receipt.
    let forked = included(100, BLOCK_B, 106, BASE_TS + RENEW_INTERVAL_SECS + 600);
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
        let p = st.windows[idx].pending.as_ref().unwrap();
        assert_eq!(p.digest, DIGEST);
        assert_eq!(p.prepared_at, BASE_TS + 123);
    }

    let recovered = included(101, BLOCK_B, 106, BASE_TS + RENEW_INTERVAL_SECS + 700);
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

    machine.cancellation().cancel();
    let late = included(101, BLOCK_B, 110, BASE_TS + RENEW_INTERVAL_SECS + 800);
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

#[cfg(any(target_os = "linux", windows))]
mod file_store_regressions {
    use super::*;
    use rustsimhub_usage_stats::{
        check_in::{Failure, Outcome},
        identity::StatisticsIdentity,
        store::FileStore,
    };
    use tempfile::TempDir;

    type QueryLog = Arc<Mutex<Vec<(u64, [u8; 32])>>>;

    struct RecordingTransport {
        prepares: Arc<Mutex<usize>>,
        submits: Arc<Mutex<usize>>,
        queries: QueryLog,
    }

    impl CheckInTransport for RecordingTransport {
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
            *self.prepares.lock().unwrap() += 1;
            Ok(DIGEST_2)
        }
        fn submit(
            &mut self,
            _: &StatisticsLease,
            _: &CheckInIntent,
            _: [u8; 32],
            _: &AttemptBudget,
        ) -> Result<(), TransportError> {
            *self.submits.lock().unwrap() += 1;
            Ok(())
        }
        fn query(
            &mut self,
            _: &StatisticsLease,
            intent: &CheckInIntent,
            digest: [u8; 32],
            _: &AttemptBudget,
        ) -> Result<Vec<u8>, TransportError> {
            self.queries
                .lock()
                .unwrap()
                .push((intent.renewal_period(), digest));
            let reply = serde_json::json!({
                "intent": intent,
                "digest": digest,
                "status": "pending",
            });
            Ok(serde_json::to_vec(&reply).unwrap())
        }
    }

    fn new_file_store(seed: u8) -> (TempDir, std::path::PathBuf, StatsPublicKey) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("stats");
        let id = StatisticsIdentity::from_seed([seed; 32]);
        let pubkey = id.public_key();
        drop(FileStore::create(&path, id).unwrap());
        (dir, path, pubkey)
    }

    #[test]
    fn stale_period_reorg_evidence_cannot_overwrite_newer_pending_after_reopen() {
        let (_dir, path, pubkey) = new_file_store(11);
        let idx = Window::Last24Hours.index();
        let policy = TestPolicy {
            min_k: 6,
            reject_proof: false,
            reorg_check: true,
        };
        {
            let store = FileStore::open(&path, pubkey).unwrap();
            let mut state = store.load().unwrap();
            state.windows[idx].period = Some(PERIOD);
            state.windows[idx].pending = Some(PendingTransaction {
                digest: DIGEST,
                prepared_at: BASE_TS + 10,
            });
            store.save(&state).unwrap();
            let mut machine = CheckInMachine::new(store, NoopTransport, FixedClock(BASE_TS + 20));
            machine.set_policy(granted()).unwrap();
            let deep = included(100, BLOCK_A, 105, BASE_TS + 200);
            assert!(matches!(
                machine
                    .apply_confirmation_evidence(
                        Window::Last24Hours,
                        PERIOD,
                        DIGEST,
                        Some(&deep),
                        &policy,
                    )
                    .unwrap(),
                ConfirmationDecision::Confirmed { .. }
            ));
        }

        // Advance the same window to period 101 with a new pending digest while
        // retaining the previous period's LastSuccess.
        {
            let store = FileStore::open(&path, pubkey).unwrap();
            let mut state = store.load().unwrap();
            state.windows[idx].period = Some(PERIOD + 1);
            state.windows[idx].pending = Some(PendingTransaction {
                digest: DIGEST_2,
                prepared_at: BASE_TS + RENEW_INTERVAL_SECS + 50,
            });
            store.save(&state).unwrap();
            let mut machine = CheckInMachine::new(
                store,
                NoopTransport,
                FixedClock(BASE_TS + RENEW_INTERVAL_SECS + 60),
            );
            machine.set_policy(granted()).unwrap();
            let forked_old = included(100, BLOCK_B, 106, BASE_TS + RENEW_INTERVAL_SECS + 100);
            let decision = machine
                .apply_confirmation_evidence(
                    Window::Last24Hours,
                    PERIOD,
                    DIGEST,
                    Some(&forked_old),
                    &policy,
                )
                .unwrap();
            assert!(matches!(
                decision,
                ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::InvalidHeight
                }
            ));
        }

        let reopened = FileStore::open(&path, pubkey).unwrap();
        let st = reopened.load().unwrap();
        assert_eq!(st.windows[idx].period, Some(PERIOD + 1));
        assert_eq!(st.windows[idx].pending.as_ref().unwrap().digest, DIGEST_2);
        assert_eq!(
            st.windows[idx].last_success.as_ref().unwrap().period,
            PERIOD
        );
    }

    #[test]
    fn cross_day_reorg_and_reopen_queries_only_original_period_and_digest() {
        let (_dir, path, pubkey) = new_file_store(12);
        let idx = Window::Last24Hours.index();
        let prepared_at = BASE_TS + 123;
        let policy = TestPolicy {
            min_k: 6,
            reject_proof: false,
            reorg_check: true,
        };
        {
            let store = FileStore::open(&path, pubkey).unwrap();
            let mut state = store.load().unwrap();
            state.windows[idx].period = Some(PERIOD);
            state.windows[idx].pending = Some(PendingTransaction {
                digest: DIGEST,
                prepared_at,
            });
            store.save(&state).unwrap();
            let mut machine = CheckInMachine::new(store, NoopTransport, FixedClock(BASE_TS + 200));
            machine.set_policy(granted()).unwrap();
            let deep = included(100, BLOCK_A, 105, BASE_TS + 200);
            assert!(matches!(
                machine
                    .apply_confirmation_evidence(
                        Window::Last24Hours,
                        PERIOD,
                        DIGEST,
                        Some(&deep),
                        &policy,
                    )
                    .unwrap(),
                ConfirmationDecision::Confirmed { .. }
            ));
            let forked = included(100, BLOCK_B, 106, BASE_TS + RENEW_INTERVAL_SECS + 600);
            assert!(matches!(
                machine
                    .apply_confirmation_evidence(
                        Window::Last24Hours,
                        PERIOD,
                        DIGEST,
                        Some(&forked),
                        &policy,
                    )
                    .unwrap(),
                ConfirmationDecision::DowngradedReorg { .. }
            ));
        }

        // Reopen on the next day and advance: must query ONLY original (PERIOD, DIGEST).
        let prepares = Arc::new(Mutex::new(0));
        let submits = Arc::new(Mutex::new(0));
        let queries = Arc::new(Mutex::new(Vec::new()));
        let store = FileStore::open(&path, pubkey).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.windows[idx].period, Some(PERIOD));
        let p = loaded.windows[idx].pending.as_ref().unwrap();
        assert_eq!(p.digest, DIGEST);
        assert_eq!(p.prepared_at, prepared_at);
        let mut machine = CheckInMachine::new(
            store,
            RecordingTransport {
                prepares: prepares.clone(),
                submits: submits.clone(),
                queries: queries.clone(),
            },
            FixedClock(BASE_TS + RENEW_INTERVAL_SECS + 1200),
        );
        machine.set_policy(granted()).unwrap();
        let outcome = machine.advance(Window::Last24Hours).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Unknown {
                digest: DIGEST,
                reason: Failure::ExpiredUnresolved
            }
        ));
        assert_eq!(*prepares.lock().unwrap(), 0);
        assert_eq!(*submits.lock().unwrap(), 0);
        assert_eq!(*queries.lock().unwrap(), vec![(PERIOD, DIGEST)]);
    }

    #[test]
    fn reorg_with_other_window_pending_clears_invalid_confirmation_without_second_pending() {
        let (_dir, path, pubkey) = new_file_store(13);
        let i24 = Window::Last24Hours.index();
        let i30 = Window::Last30Days.index();
        let policy = TestPolicy {
            min_k: 6,
            reject_proof: false,
            reorg_check: true,
        };
        {
            let store = FileStore::open(&path, pubkey).unwrap();
            let mut state = store.load().unwrap();
            state.windows[i24].period = Some(PERIOD);
            state.windows[i24].pending = Some(PendingTransaction {
                digest: DIGEST,
                prepared_at: BASE_TS + 50,
            });
            store.save(&state).unwrap();
            let mut machine = CheckInMachine::new(store, NoopTransport, FixedClock(BASE_TS + 100));
            machine.set_policy(granted()).unwrap();
            let deep = included(100, BLOCK_A, 105, BASE_TS + 100);
            assert!(matches!(
                machine
                    .apply_confirmation_evidence(
                        Window::Last24Hours,
                        PERIOD,
                        DIGEST,
                        Some(&deep),
                        &policy,
                    )
                    .unwrap(),
                ConfirmationDecision::Confirmed { .. }
            ));
        }
        {
            let store = FileStore::open(&path, pubkey).unwrap();
            let mut state = store.load().unwrap();
            state.windows[i30].period = Some(PERIOD);
            state.windows[i30].pending = Some(PendingTransaction {
                digest: DIGEST_2,
                prepared_at: BASE_TS + 120,
            });
            store.save(&state).unwrap();
            let mut machine = CheckInMachine::new(store, NoopTransport, FixedClock(BASE_TS + 150));
            machine.set_policy(granted()).unwrap();
            let forked = included(100, BLOCK_B, 106, BASE_TS + 150);
            assert!(matches!(
                machine
                    .apply_confirmation_evidence(
                        Window::Last24Hours,
                        PERIOD,
                        DIGEST,
                        Some(&forked),
                        &policy,
                    )
                    .unwrap(),
                ConfirmationDecision::DowngradedReorg { .. }
            ));
        }

        let store = FileStore::open(&path, pubkey).unwrap();
        let st = store.load().unwrap();
        assert!(st.windows[i24].last_success.is_none());
        assert!(st.windows[i24].pending.is_none());
        assert_eq!(st.windows[i30].pending.as_ref().unwrap().digest, DIGEST_2);
        let mut machine = CheckInMachine::new(store, NoopTransport, FixedClock(BASE_TS + 300));
        machine.set_policy(granted()).unwrap();
        assert!(matches!(
            machine.advance(Window::Last24Hours).unwrap(),
            Outcome::Failed {
                reason: Failure::AlreadyAttempted
            }
        ));
    }

    #[test]
    fn last_success_rejects_mismatched_prepared_at_period_or_future_time() {
        let (_dir, path, pubkey) = new_file_store(14);
        let store = FileStore::open(&path, pubkey).unwrap();
        let idx = Window::Last24Hours.index();
        let mut bad_period = store.load().unwrap();
        bad_period.windows[idx].period = Some(PERIOD + 1);
        bad_period.windows[idx].last_success = Some(LastSuccess {
            period: PERIOD,
            confirmed_at: BASE_TS + 50,
            prepared_at: Some(BASE_TS + RENEW_INTERVAL_SECS),
            confirmation: None,
        });
        assert_eq!(store.save(&bad_period), Err(StoreError::InvalidState));

        let mut bad_order = store.load().unwrap();
        bad_order.windows[idx].period = Some(PERIOD);
        bad_order.windows[idx].last_success = Some(LastSuccess {
            period: PERIOD,
            confirmed_at: BASE_TS + 50,
            prepared_at: Some(BASE_TS + 51),
            confirmation: None,
        });
        assert_eq!(store.save(&bad_order), Err(StoreError::InvalidState));
    }

    #[test]
    fn grant_disk_persistence_round_trips_and_rejects_corrupt_bytes() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("grant.json");
        let policy = TestGrantPolicy {
            max_ttl: 3600,
            max_renewals: 2,
        };
        let grant = LongTermGrant::issue(
            [9; 16],
            binding(),
            owner(1),
            enabled_snap(1),
            1000,
            1800,
            &policy,
        )
        .unwrap();
        std::fs::write(&file, grant.persist_json().unwrap()).unwrap();
        let restored = LongTermGrant::restore_json(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(restored, grant);
        std::fs::write(&file, b"{corrupt").unwrap();
        assert_eq!(
            LongTermGrant::restore_json(&std::fs::read(&file).unwrap()),
            Err(AuthError::InvalidInput)
        );
    }
}

#[test]
fn long_term_grant_lifecycle_enforces_policy_tightening_owner_gen_and_corrupt_json() {
    let b = binding();
    let o = owner(1);
    let snap = enabled_snap(1);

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
        LongTermGrant::issue([1; 16], b.clone(), o.clone(), snap, 1000, 3600, &policy).unwrap();
    assert!(grant.authorize(&b, &o, snap, 1500, &policy).is_ok());
    assert_eq!(
        grant.authorize(&b, &o, snap, 4600, &policy),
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

    // Policy tightening of max_ttl invalidates an already-issued grant.
    let tighter_ttl = TestGrantPolicy {
        max_ttl: 1800,
        max_renewals: 2,
    };
    assert_eq!(
        grant.authorize(&b, &o, snap, 1500, &tighter_ttl),
        Err(AuthError::PolicyTightened)
    );
    assert_eq!(
        grant.renew(&o, snap, 1500, 1200, &tighter_ttl),
        Err(AuthError::PolicyTightened)
    );

    // Renewal updates renewed_at/renewals/revision and enforces max_renewals.
    grant.renew(&o, snap, 2000, 1800, &policy).unwrap();
    assert_eq!(grant.renewals, 1);
    assert_eq!(grant.revision, 1);
    // Tightening max_renewals below already-performed renewals denies authorization.
    let tighter_renewals = TestGrantPolicy {
        max_ttl: 3600,
        max_renewals: 0,
    };
    assert_eq!(
        grant.authorize(&b, &o, snap, 2100, &tighter_renewals),
        Err(AuthError::PolicyTightened)
    );
    grant.renew(&o, snap, 3000, 1800, &policy).unwrap();
    assert_eq!(grant.renewals, 2);
    assert_eq!(grant.revision, 2);
    assert_eq!(
        grant.renew(&o, snap, 3100, 600, &policy),
        Err(AuthError::Exhausted)
    );

    // Corrupt/tampered JSON records fail closed unconditionally.
    let mut bad_duration = grant.clone();
    bad_duration.expires_at = bad_duration.renewed_at + MAX_GRANT_LIFETIME_SECS + 1;
    assert_eq!(
        LongTermGrant::restore_json(&bad_duration.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut bad_rev = grant.clone();
    bad_rev.revision = bad_rev.renewals + 1; // not revoked
    assert_eq!(
        LongTermGrant::restore_json(&bad_rev.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut bad_revoked = grant.clone();
    bad_revoked.revoked_at = Some(0);
    bad_revoked.revision = bad_revoked.renewals + 1;
    assert_eq!(
        LongTermGrant::restore_json(&bad_revoked.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut bad_renewed_at = grant.clone();
    bad_renewed_at.renewed_at = bad_renewed_at.issued_at - 1;
    assert_eq!(
        LongTermGrant::restore_json(&bad_renewed_at.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut bad_binding = grant.clone();
    bad_binding.binding.realm = "not-a-uuid".into();
    assert_eq!(
        LongTermGrant::restore_json(&bad_binding.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut zero_core = grant.clone();
    zero_core.binding.core_public_key = [0; 32];
    assert_eq!(
        LongTermGrant::restore_json(&zero_core.persist_json().unwrap()),
        Err(AuthError::InvalidInput)
    );
    let mut extra: serde_json::Value =
        serde_json::from_slice(&grant.persist_json().unwrap()).unwrap();
    extra["unknown"] = serde_json::json!(true);
    assert_eq!(
        LongTermGrant::restore_json(&serde_json::to_vec(&extra).unwrap()),
        Err(AuthError::InvalidInput)
    );
    assert_eq!(
        LongTermGrant::restore_json(&vec![b' '; MAX_GRANT_JSON_BYTES + 1]),
        Err(AuthError::InvalidInput)
    );

    // Owner generation rotation: stale generation cannot revoke; newer generation can.
    let mut initial = StoredState::default();
    let idx = Window::Last24Hours.index();
    initial.windows[idx].period = Some(PERIOD);
    initial.windows[idx].pending = Some(PendingTransaction {
        digest: DIGEST,
        prepared_at: BASE_TS + 10,
    });
    let shared = Arc::new(Mutex::new(initial));
    let mut machine = CheckInMachine::new(
        MemStore {
            key: StatsPublicKey::from_bytes([4; 32]),
            state: shared,
        },
        NoopTransport,
        FixedClock(BASE_TS + 20),
    );
    machine.set_policy(granted()).unwrap();
    let cancel = machine.cancellation();
    let mut rotated_grant =
        LongTermGrant::issue([2; 16], b.clone(), owner(2), snap, 1000, 1800, &policy).unwrap();
    assert_eq!(
        rotated_grant.revoke(&owner(1), 1100, &cancel),
        Err(AuthError::OwnerGenerationChanged)
    );
    assert!(rotated_grant.revoked_at.is_none());
    rotated_grant.revoke(&owner(3), 1100, &cancel).unwrap();
    assert_eq!(
        rotated_grant.authorize(&b, &owner(2), snap, 1101, &policy),
        Err(AuthError::Revoked)
    );
    let reloaded = LongTermGrant::restore_json(&rotated_grant.persist_json().unwrap()).unwrap();
    assert_eq!(
        reloaded.authorize(&b, &owner(2), snap, 1101, &policy),
        Err(AuthError::Revoked)
    );
}

#[test]
fn concurrent_revocation_serializes_cleanly_with_confirmation_commit() {
    for _ in 0..8 {
        let mut initial = StoredState::default();
        let idx = Window::Last24Hours.index();
        initial.windows[idx].period = Some(PERIOD);
        initial.windows[idx].pending = Some(PendingTransaction {
            digest: DIGEST,
            prepared_at: BASE_TS + 10,
        });
        let shared = Arc::new(Mutex::new(initial));
        let mut machine = CheckInMachine::new(
            MemStore {
                key: StatsPublicKey::from_bytes([5; 32]),
                state: shared.clone(),
            },
            NoopTransport,
            FixedClock(BASE_TS + 20),
        );
        machine.set_policy(granted()).unwrap();
        let cancel = machine.cancellation();
        let policy = TestGrantPolicy {
            max_ttl: 3600,
            max_renewals: 1,
        };
        let mut grant = LongTermGrant::issue(
            [3; 16],
            binding(),
            owner(1),
            enabled_snap(1),
            1000,
            1800,
            &policy,
        )
        .unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let b2 = barrier.clone();
        let revoker = std::thread::spawn(move || {
            b2.wait();
            grant.revoke(&owner(1), 1200, &cancel).unwrap();
        });
        barrier.wait();
        let confirm_policy = TestPolicy {
            min_k: 6,
            reject_proof: false,
            reorg_check: true,
        };
        let first = machine
            .apply_confirmation_evidence(
                Window::Last24Hours,
                PERIOD,
                DIGEST,
                Some(&included(100, BLOCK_A, 105, BASE_TS + 100)),
                &confirm_policy,
            )
            .unwrap();
        revoker.join().unwrap();
        if matches!(first, ConfirmationDecision::Unknown { .. }) {
            assert!(shared.lock().unwrap().windows[idx].last_success.is_none());
        }
        // After revocation completes, no further confirmation write may ever succeed.
        let after = machine
            .apply_confirmation_evidence(
                Window::Last24Hours,
                PERIOD,
                DIGEST,
                Some(&included(100, BLOCK_A, 110, BASE_TS + 200)),
                &confirm_policy,
            )
            .unwrap();
        assert!(matches!(after, ConfirmationDecision::Unknown { .. }));
    }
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
