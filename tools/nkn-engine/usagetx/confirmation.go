// SPDX-License-Identifier: AGPL-3.0-only
package usagetx

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
)

const MaxInclusionProofBytes = 4096

// ConfirmationPolicy gates managed transaction confirmation. A nil policy keeps
// the production default ("unknown") and never releases a pending nonce.
type ConfirmationPolicy interface {
	PolicyID() string
	MinConfirmations() uint64
	VerifyInclusion(ev TransactionEvidence) error
	SupportsReorgCheck() bool
}

type TransactionEvidence struct {
	Digest     string `json:"digest"`
	Kind       string `json:"kind"`
	Height     uint64 `json:"height,omitempty"`
	BlockHash  string `json:"block_hash,omitempty"`
	TipHeight  uint64 `json:"tip_height,omitempty"`
	Proof      []byte `json:"proof,omitempty"`
	ObservedAt uint64 `json:"observed_at,omitempty"`
}

type ConfirmationResult struct {
	State         string `json:"state"`
	Reason        string `json:"reason,omitempty"`
	Height        uint64 `json:"height,omitempty"`
	BlockHash     string `json:"block_hash,omitempty"`
	TipHeight     uint64 `json:"tip_height,omitempty"`
	Confirmations uint64 `json:"confirmations,omitempty"`
	PolicyID      string `json:"policy_id,omitempty"`
}

var (
	ErrProofRejected     = errors.New("inclusion proof rejected")
	ErrReorgDetected     = errors.New("chain reorg detected")
	ErrBlockHashMismatch = errors.New("block hash mismatch")
)

func isHex32(s string) bool {
	if len(s) != 64 {
		return false
	}
	b, err := hex.DecodeString(s)
	if err != nil || len(b) != 32 {
		return false
	}
	for _, v := range b {
		if v != 0 {
			return true
		}
	}
	return false
}

func ParseTransactionEvidence(raw []byte, expectedDigest string) (TransactionEvidence, error) {
	if len(raw) == 0 || len(raw) > 16*1024 || !isHex32(expectedDigest) {
		return TransactionEvidence{}, ErrInvalid
	}
	var ev TransactionEvidence
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&ev); err != nil {
		return TransactionEvidence{}, ErrInvalid
	}
	if ev.Digest != expectedDigest {
		return TransactionEvidence{}, ErrInvalid
	}
	if len(ev.Proof) > MaxInclusionProofBytes {
		return TransactionEvidence{}, ErrInvalid
	}
	switch ev.Kind {
	case "rpc_accepted_only", "mempool_only", "subscription_present_only", "included_transaction":
	default:
		return TransactionEvidence{}, ErrInvalid
	}
	return ev, nil
}

// EvaluateConfirmation mirrors crates/usage-stats/src/confirmation.rs.
// RPC acceptance, mempool status, or subscription presence alone never confirms.
func EvaluateConfirmation(
	expectedDigest string,
	prev *ConfirmationResult,
	ev *TransactionEvidence,
	policy ConfirmationPolicy,
) ConfirmationResult {
	if policy == nil || policy.PolicyID() == "" || policy.MinConfirmations() == 0 {
		return ConfirmationResult{State: "unknown", Reason: "no_approved_policy"}
	}
	if !isHex32(expectedDigest) {
		return ConfirmationResult{State: "unknown", Reason: "digest_mismatch"}
	}
	if ev == nil {
		return ConfirmationResult{State: "unknown", Reason: "missing_evidence"}
	}
	if ev.Digest != expectedDigest {
		return ConfirmationResult{State: "unknown", Reason: "digest_mismatch"}
	}
	switch ev.Kind {
	case "rpc_accepted_only", "subscription_present_only":
		return ConfirmationResult{State: "unknown", Reason: "not_included"}
	case "mempool_only":
		if prev != nil && prev.State == "confirmed" && policy.SupportsReorgCheck() {
			return ConfirmationResult{State: "downgraded_reorg", Reason: "reorg_detected"}
		}
		return ConfirmationResult{State: "pending", Reason: "mempool_only"}
	case "included_transaction":
		if ev.Height == 0 || ev.TipHeight < ev.Height || !isHex32(ev.BlockHash) || ev.ObservedAt == 0 {
			return ConfirmationResult{State: "unknown", Reason: "invalid_height"}
		}
		if len(ev.Proof) == 0 || len(ev.Proof) > MaxInclusionProofBytes {
			return ConfirmationResult{State: "unknown", Reason: "proof_missing"}
		}
		if err := policy.VerifyInclusion(*ev); err != nil {
			if prev != nil && prev.State == "confirmed" &&
				(errors.Is(err, ErrReorgDetected) || errors.Is(err, ErrBlockHashMismatch)) {
				reason := "reorg_detected"
				if errors.Is(err, ErrBlockHashMismatch) {
					reason = "block_hash_mismatch"
				}
				return ConfirmationResult{State: "downgraded_reorg", Reason: reason}
			}
			return ConfirmationResult{State: "unknown", Reason: "proof_rejected"}
		}
		confirmations := ev.TipHeight - ev.Height + 1
		if prev != nil && prev.State == "confirmed" {
			if ev.Height != prev.Height || ev.BlockHash != prev.BlockHash {
				return ConfirmationResult{State: "downgraded_reorg", Reason: "block_hash_mismatch"}
			}
			if ev.TipHeight < prev.TipHeight {
				return ConfirmationResult{State: "downgraded_reorg", Reason: "stale_tip"}
			}
		}
		if confirmations < policy.MinConfirmations() {
			if prev != nil && prev.State == "confirmed" {
				return ConfirmationResult{State: "downgraded_reorg", Reason: "insufficient_depth"}
			}
			return ConfirmationResult{
				State:         "pending",
				Reason:        "insufficient_depth",
				Height:        ev.Height,
				BlockHash:     ev.BlockHash,
				TipHeight:     ev.TipHeight,
				Confirmations: confirmations,
				PolicyID:      policy.PolicyID(),
			}
		}
		return ConfirmationResult{
			State:         "confirmed",
			Height:        ev.Height,
			BlockHash:     ev.BlockHash,
			TipHeight:     ev.TipHeight,
			Confirmations: confirmations,
			PolicyID:      policy.PolicyID(),
		}
	default:
		return ConfirmationResult{State: "unknown", Reason: "not_included"}
	}
}
