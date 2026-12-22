// SPDX-License-Identifier: AGPL-3.0-only
//! Policy-gated chain confirmation, inclusion proof, depth, and reorg evaluation.
//! Default production policy is `UnapprovedConfirmationPolicy` (fail-closed `Unknown`).
use serde::{Deserialize, Serialize};

pub const MAX_INCLUSION_PROOF_BYTES: usize = 4096;
pub const MAX_POLICY_ID_BYTES: usize = 64;

fn valid_policy_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_POLICY_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmationReceipt {
    pub digest: [u8; 32],
    pub height: u64,
    pub block_hash: [u8; 32],
    pub tip_height: u64,
    pub confirmations: u64,
    pub policy_id: String,
    pub verified_at: u64,
}

impl ConfirmationReceipt {
    pub fn validate(&self) -> bool {
        self.digest != [0; 32]
            && self.block_hash != [0; 32]
            && self.height > 0
            && self.tip_height >= self.height
            && self
                .tip_height
                .checked_sub(self.height)
                .and_then(|delta| delta.checked_add(1))
                == Some(self.confirmations)
            && valid_policy_id(&self.policy_id)
            && self.verified_at > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    RpcAcceptedOnly,
    MempoolOnly,
    SubscriptionPresentOnly,
    IncludedTransaction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InclusionProof {
    pub format: u16,
    pub scheme: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainEvidence {
    pub digest: [u8; 32],
    pub kind: EvidenceKind,
    pub height: Option<u64>,
    pub block_hash: Option<[u8; 32]>,
    pub tip_height: Option<u64>,
    pub proof: Option<InclusionProof>,
    pub observed_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationReason {
    NoApprovedPolicy,
    MissingEvidence,
    NotIncluded,
    DigestMismatch,
    ProofMissing,
    ProofRejected,
    InsufficientDepth,
    InvalidHeight,
    BlockHashMismatch,
    ReorgDetected,
    StaleTip,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConfirmationDecision {
    Unknown {
        reason: ConfirmationReason,
    },
    Pending {
        height: Option<u64>,
        confirmations: u64,
    },
    Confirmed {
        receipt: ConfirmationReceipt,
    },
    DowngradedReorg {
        previous_receipt: ConfirmationReceipt,
        reason: ConfirmationReason,
    },
}

/// Caller-supplied chain verification policy. Production remains on
/// `UnapprovedConfirmationPolicy` until a trust root, proof scheme, and minimum
/// confirmation depth are explicitly approved.
pub trait ConfirmationPolicy {
    fn policy_id(&self) -> Option<&str>;
    fn min_confirmations(&self) -> Option<u64>;
    fn verify_inclusion(&self, evidence: &ChainEvidence) -> Result<(), ConfirmationReason>;
    fn supports_reorg_check(&self) -> bool {
        false
    }
}

/// Default fail-closed policy: never confirms and never silently clears state.
pub struct UnapprovedConfirmationPolicy;

impl ConfirmationPolicy for UnapprovedConfirmationPolicy {
    fn policy_id(&self) -> Option<&str> {
        None
    }

    fn min_confirmations(&self) -> Option<u64> {
        None
    }

    fn verify_inclusion(&self, _evidence: &ChainEvidence) -> Result<(), ConfirmationReason> {
        Err(ConfirmationReason::NoApprovedPolicy)
    }
}

/// Pure confirmation, depth, proof, and reorg evaluator.
/// RPC acceptance, mempool presence, or subscription lookup alone can never confirm.
pub fn evaluate_confirmation(
    expected_digest: [u8; 32],
    previous: Option<&ConfirmationReceipt>,
    evidence: Option<&ChainEvidence>,
    policy: &dyn ConfirmationPolicy,
) -> ConfirmationDecision {
    let Some(policy_id) = policy.policy_id().filter(|id| valid_policy_id(id)) else {
        return ConfirmationDecision::Unknown {
            reason: ConfirmationReason::NoApprovedPolicy,
        };
    };
    let Some(min_k) = policy.min_confirmations().filter(|k| *k > 0) else {
        return ConfirmationDecision::Unknown {
            reason: ConfirmationReason::NoApprovedPolicy,
        };
    };
    if expected_digest == [0; 32] {
        return ConfirmationDecision::Unknown {
            reason: ConfirmationReason::DigestMismatch,
        };
    }
    let Some(ev) = evidence else {
        return ConfirmationDecision::Unknown {
            reason: ConfirmationReason::MissingEvidence,
        };
    };
    if ev.digest != expected_digest {
        return ConfirmationDecision::Unknown {
            reason: ConfirmationReason::DigestMismatch,
        };
    }
    match ev.kind {
        EvidenceKind::RpcAcceptedOnly | EvidenceKind::SubscriptionPresentOnly => {
            ConfirmationDecision::Unknown {
                reason: ConfirmationReason::NotIncluded,
            }
        }
        EvidenceKind::MempoolOnly => {
            if let Some(prev) = previous.filter(|_| policy.supports_reorg_check()) {
                ConfirmationDecision::DowngradedReorg {
                    previous_receipt: prev.clone(),
                    reason: ConfirmationReason::ReorgDetected,
                }
            } else {
                ConfirmationDecision::Pending {
                    height: None,
                    confirmations: 0,
                }
            }
        }
        EvidenceKind::IncludedTransaction => {
            let (Some(height), Some(block_hash), Some(tip_height)) =
                (ev.height, ev.block_hash, ev.tip_height)
            else {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::InvalidHeight,
                };
            };
            if height == 0 || tip_height < height || block_hash == [0; 32] || ev.observed_at == 0 {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::InvalidHeight,
                };
            }
            let Some(confirmations) = tip_height
                .checked_sub(height)
                .and_then(|d| d.checked_add(1))
            else {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::InvalidHeight,
                };
            };
            let Some(proof) = ev.proof.as_ref() else {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::ProofMissing,
                };
            };
            if proof.bytes.is_empty()
                || proof.bytes.len() > MAX_INCLUSION_PROOF_BYTES
                || !valid_policy_id(&proof.scheme)
            {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::ProofRejected,
                };
            }
            if let Err(reason) = policy.verify_inclusion(ev) {
                if let Some(prev) = previous.filter(|_| {
                    matches!(
                        reason,
                        ConfirmationReason::ReorgDetected | ConfirmationReason::BlockHashMismatch
                    )
                }) {
                    return ConfirmationDecision::DowngradedReorg {
                        previous_receipt: prev.clone(),
                        reason,
                    };
                }
                return ConfirmationDecision::Unknown { reason };
            }
            if let Some(prev) = previous {
                if prev.digest != expected_digest {
                    return ConfirmationDecision::Unknown {
                        reason: ConfirmationReason::DigestMismatch,
                    };
                }
                if height != prev.height || block_hash != prev.block_hash {
                    return ConfirmationDecision::DowngradedReorg {
                        previous_receipt: prev.clone(),
                        reason: ConfirmationReason::BlockHashMismatch,
                    };
                }
                if tip_height < prev.tip_height {
                    return ConfirmationDecision::DowngradedReorg {
                        previous_receipt: prev.clone(),
                        reason: ConfirmationReason::StaleTip,
                    };
                }
            }
            if confirmations < min_k {
                if let Some(prev) = previous {
                    return ConfirmationDecision::DowngradedReorg {
                        previous_receipt: prev.clone(),
                        reason: ConfirmationReason::InsufficientDepth,
                    };
                }
                return ConfirmationDecision::Pending {
                    height: Some(height),
                    confirmations,
                };
            }
            let receipt = ConfirmationReceipt {
                digest: expected_digest,
                height,
                block_hash,
                tip_height,
                confirmations,
                policy_id: policy_id.to_owned(),
                verified_at: ev.observed_at,
            };
            if !receipt.validate() {
                return ConfirmationDecision::Unknown {
                    reason: ConfirmationReason::InvalidHeight,
                };
            }
            ConfirmationDecision::Confirmed { receipt }
        }
    }
}
