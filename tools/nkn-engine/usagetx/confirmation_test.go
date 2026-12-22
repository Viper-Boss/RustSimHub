// SPDX-License-Identifier: AGPL-3.0-only
package usagetx

import (
	"errors"
	"strings"
	"testing"
)

type stubConfirmPolicy struct {
	id         string
	minK       uint64
	verifyErr  error
	reorgCheck bool
}

func (p stubConfirmPolicy) PolicyID() string              { return p.id }
func (p stubConfirmPolicy) MinConfirmations() uint64      { return p.minK }
func (p stubConfirmPolicy) VerifyInclusion(TransactionEvidence) error { return p.verifyErr }
func (p stubConfirmPolicy) SupportsReorgCheck() bool      { return p.reorgCheck }

func TestEvaluateConfirmationRejectsNilPolicyAndNonInclusion(t *testing.T) {
	digest := strings.Repeat("a", 64)
	blockA := strings.Repeat("b", 64)
	ev := TransactionEvidence{
		Digest:     digest,
		Kind:       "included_transaction",
		Height:     10,
		BlockHash:  blockA,
		TipHeight:  20,
		Proof:      []byte{1, 2, 3},
		ObservedAt: 1000,
	}
	if r := EvaluateConfirmation(digest, nil, &ev, nil); r.State != "unknown" || r.Reason != "no_approved_policy" {
		t.Fatalf("expected unknown/no_approved_policy, got %+v", r)
	}
	policy := stubConfirmPolicy{id: "test/v1", minK: 6, reorgCheck: true}
	for _, kind := range []string{"rpc_accepted_only", "subscription_present_only"} {
		bad := TransactionEvidence{Digest: digest, Kind: kind, ObservedAt: 1000}
		if r := EvaluateConfirmation(digest, nil, &bad, policy); r.State != "unknown" {
			t.Fatalf("kind %s must never confirm, got %+v", kind, r)
		}
	}
	mempool := TransactionEvidence{Digest: digest, Kind: "mempool_only", ObservedAt: 1000}
	if r := EvaluateConfirmation(digest, nil, &mempool, policy); r.State != "pending" {
		t.Fatalf("expected pending for mempool_only, got %+v", r)
	}
	noProof := ev
	noProof.Proof = nil
	if r := EvaluateConfirmation(digest, nil, &noProof, policy); r.State != "unknown" || r.Reason != "proof_missing" {
		t.Fatalf("expected proof_missing, got %+v", r)
	}
	badProof := stubConfirmPolicy{id: "test/v1", minK: 6, verifyErr: errors.New("bad proof")}
	if r := EvaluateConfirmation(digest, nil, &ev, badProof); r.State != "unknown" || r.Reason != "proof_rejected" {
		t.Fatalf("expected proof_rejected, got %+v", r)
	}
}

func TestEvaluateConfirmationDepthReorgAndRecovery(t *testing.T) {
	digest := strings.Repeat("a", 64)
	blockA := strings.Repeat("b", 64)
	blockB := strings.Repeat("c", 64)
	policy := stubConfirmPolicy{id: "test/v1", minK: 6, reorgCheck: true}

	shallow := TransactionEvidence{
		Digest: digest, Kind: "included_transaction", Height: 100, BlockHash: blockA,
		TipHeight: 104, Proof: []byte{1}, ObservedAt: 1000,
	}
	r1 := EvaluateConfirmation(digest, nil, &shallow, policy)
	if r1.State != "pending" || r1.Confirmations != 5 {
		t.Fatalf("expected pending(5), got %+v", r1)
	}
	deep := shallow
	deep.TipHeight = 105
	r2 := EvaluateConfirmation(digest, nil, &deep, policy)
	if r2.State != "confirmed" || r2.Confirmations != 6 {
		t.Fatalf("expected confirmed(6), got %+v", r2)
	}
	forked := deep
	forked.BlockHash = blockB
	forked.TipHeight = 106
	r3 := EvaluateConfirmation(digest, &r2, &forked, policy)
	if r3.State != "downgraded_reorg" || r3.Reason != "block_hash_mismatch" {
		t.Fatalf("expected downgraded_reorg, got %+v", r3)
	}
	recovered := forked
	recovered.Height = 101
	r4 := EvaluateConfirmation(digest, nil, &recovered, policy)
	if r4.State != "confirmed" || r4.BlockHash != blockB {
		t.Fatalf("expected recovered confirmed, got %+v", r4)
	}
}
