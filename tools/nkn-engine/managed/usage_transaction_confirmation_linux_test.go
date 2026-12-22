// SPDX-License-Identifier: AGPL-3.0-only
package managed

import (
	"fmt"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/Viper-Boss/RustSimHub/tools/nkn-engine/usagetx"
)

type testTxPolicy struct {
	minK uint64
}

func (p testTxPolicy) PolicyID() string                          { return "test-managed/v1" }
func (p testTxPolicy) MinConfirmations() uint64                  { return p.minK }
func (p testTxPolicy) VerifyInclusion(usagetx.TransactionEvidence) error { return nil }
func (p testTxPolicy) SupportsReorgCheck() bool                  { return true }

func TestTransactionConfirmationNilDefaultAndReorgPreservesConsumedNonce(t *testing.T) {
	r := signedFixture(t)
	blockA := strings.Repeat("b", 64)
	blockB := strings.Repeat("c", 64)
	var stage atomic.Int32
	var submits atomic.Int32

	c, ctx := transactionTLS(t, func(w http.ResponseWriter, req *http.Request) {
		method, _ := rpcMethod(t, req)
		switch method {
		case "getnoncebyaddr":
			reply(w, `{"nonce":0,"nonceInTxPool":0}`)
		case "sendrawtransaction":
			submits.Add(1)
			reply(w, fmt.Sprintf("%q", r.Digest))
		case "gettransaction":
			switch stage.Load() {
			case 0:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":100,"block_hash":%q,"tip_height":104,"proof":"AQID","observed_at":1000}`, r.Digest, blockA))
			case 1:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":100,"block_hash":%q,"tip_height":105,"proof":"AQID","observed_at":1005}`, r.Digest, blockA))
			case 2:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":100,"block_hash":%q,"tip_height":106,"proof":"AQID","observed_at":1010}`, r.Digest, blockB))
			default:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":101,"block_hash":%q,"tip_height":106,"proof":"AQID","observed_at":1015}`, r.Digest, blockB))
			}
		}
	})

	if _, err := c.execute(ctx, usagetx.Preflight, preflight(r)); err != nil {
		t.Fatal(err)
	}
	if _, err := c.execute(ctx, usagetx.Submit, r); err != nil {
		t.Fatal(err)
	}

	// Default nil policy must stay "unknown" even on a deep included proof.
	stage.Store(1)
	rep, err := c.execute(ctx, usagetx.Query, query(r))
	if err != nil || rep.State != "unknown" {
		t.Fatalf("nil policy must remain unknown, got rep=%+v err=%v", rep, err)
	}

	// Inject test policy: shallow -> pending, deep -> confirmed, fork -> downgraded_reorg,
	// canonical branch -> confirmed again; reserved.consumed stays true (no resubmit).
	c.confirmationPolicy = testTxPolicy{minK: 6}

	stage.Store(0)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "pending" {
		t.Fatalf("expected pending, got rep=%+v err=%v", rep, err)
	}
	stage.Store(1)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "confirmed" {
		t.Fatalf("expected confirmed, got rep=%+v err=%v", rep, err)
	}
	stage.Store(2)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "downgraded_reorg" {
		t.Fatalf("expected downgraded_reorg, got rep=%+v err=%v", rep, err)
	}
	if c.reserved == nil || !c.reserved.consumed {
		t.Fatal("reorg downgrade must keep reserved.consumed == true")
	}
	stage.Store(3)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "confirmed" {
		t.Fatalf("expected recovered confirmed, got rep=%+v err=%v", rep, err)
	}
	if submits.Load() != 1 {
		t.Fatalf("expected exactly 1 submit, got %d", submits.Load())
	}
}

func TestTransactionReorgBlocksNewPreflightAndAllowsRestartQueryOnly(t *testing.T) {
	r := signedFixture(t)
	blockA := strings.Repeat("b", 64)
	blockB := strings.Repeat("c", 64)
	var stage atomic.Int32
	var localNonce, localSubmits, localQueries atomic.Int32
	c, ctx := transactionTLS(t, func(w http.ResponseWriter, req *http.Request) {
		method, _ := rpcMethod(t, req)
		switch method {
		case "getnoncebyaddr":
			localNonce.Add(1)
			reply(w, `{"nonce":0,"nonceInTxPool":0}`)
		case "sendrawtransaction":
			localSubmits.Add(1)
			reply(w, fmt.Sprintf("%q", r.Digest))
		case "gettransaction":
			localQueries.Add(1)
			switch stage.Load() {
			case 0:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":100,"block_hash":%q,"tip_height":105,"proof":"AQID","observed_at":1005}`, r.Digest, blockA))
			case 1:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":100,"block_hash":%q,"tip_height":106,"proof":"AQID","observed_at":1010}`, r.Digest, blockB))
			default:
				reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":101,"block_hash":%q,"tip_height":107,"proof":"AQID","observed_at":87000}`, r.Digest, blockB))
			}
		}
	})
	c.confirmationPolicy = testTxPolicy{minK: 6}

	if _, err := c.execute(ctx, usagetx.Preflight, preflight(r)); err != nil {
		t.Fatal(err)
	}
	if _, err := c.execute(ctx, usagetx.Submit, r); err != nil {
		t.Fatal(err)
	}
	stage.Store(0)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "confirmed" {
		t.Fatalf("expected confirmed, got rep=%+v err=%v", rep, err)
	}
	stage.Store(1)
	if rep, err := c.execute(ctx, usagetx.Query, query(r)); err != nil || rep.State != "downgraded_reorg" {
		t.Fatalf("expected downgraded_reorg, got rep=%+v err=%v", rep, err)
	}
	// New preflight and foreign-digest query must be rejected after reorg downgrade.
	if _, err := c.execute(ctx, usagetx.Preflight, preflight(r)); err == nil {
		t.Fatal("expected preflight after downgraded_reorg to be rejected")
	}
	foreign := query(r)
	foreign.Digest = strings.Repeat("d", 64)
	if _, err := c.execute(ctx, usagetx.Query, foreign); err == nil {
		t.Fatal("expected foreign-digest query after downgraded_reorg to be rejected")
	}
	// Simulated restart (nil reserved) may only query the original digest with zero new submits.
	restarted, rctx := transactionTLS(t, func(w http.ResponseWriter, req *http.Request) {
		method, _ := rpcMethod(t, req)
		switch method {
		case "getnoncebyaddr":
			t.Error("restarted query must not call getnoncebyaddr")
		case "sendrawtransaction":
			t.Error("restarted query must not call sendrawtransaction")
		case "gettransaction":
			reply(w, fmt.Sprintf(`{"digest":%q,"kind":"included_transaction","height":101,"block_hash":%q,"tip_height":107,"proof":"AQID","observed_at":87000}`, r.Digest, blockB))
		}
	})
	restarted.confirmationPolicy = testTxPolicy{minK: 6}
	if rep, err := restarted.execute(rctx, usagetx.Query, query(r)); err != nil || rep.State != "confirmed" {
		t.Fatalf("expected restarted original-digest query to confirm, got rep=%+v err=%v", rep, err)
	}
	if localNonce.Load() != 1 || localSubmits.Load() != 1 {
		t.Fatalf("expected 1 nonce and 1 submit, got nonce=%d submit=%d", localNonce.Load(), localSubmits.Load())
	}
}
