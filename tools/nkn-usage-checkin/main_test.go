// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/nknorg/nkn/v2/pb"
	"github.com/nknorg/nkn/v2/transaction"
	"google.golang.org/protobuf/proto"
)

type fixture struct {
	t          *testing.T
	confirmed  uint64
	height     uint32
	lost       bool
	queued     *pb.Subscribe
	expires    map[string]uint32
	lastSigned string
	attempts   int
	beforeSend func()
	included   map[string]uint64
	hash       string
	down       string // method that cannot reach the node
	calls      []string
}

func (f *fixture) call(_ context.Context, method string, params map[string]string, out any) error {
	f.t.Helper()
	f.calls = append(f.calls, method)
	if f.down == method {
		return errors.New("node unreachable")
	}
	switch method {
	case "gettransaction":
		nonce, ok := f.included[params["hash"]]
		if !ok {
			return &rpcError{method: method, code: -44001}
		}
		body, _ := json.Marshal(map[string]any{"hash": params["hash"], "nonce": nonce})
		return json.Unmarshal(body, out)
	case "getnoncebyaddr":
		queued := f.confirmed
		if f.queued != nil {
			queued++
		}
		*out.(*nonceStatus) = nonceStatus{Confirmed: &f.confirmed, Queued: &queued, Height: f.height}
	case "getsubscription":
		return json.Unmarshal([]byte(`{"expiresAt":`+uintText(f.expires[params["topic"]])+`}`), out)
	case "sendrawtransaction":
		if f.beforeSend != nil {
			f.beforeSend()
		}
		f.attempts++
		bytes, err := hex.DecodeString(params["tx"])
		if err != nil {
			f.t.Fatal(err)
		}
		var tx transaction.Transaction
		if err := tx.Unmarshal(bytes); err != nil {
			f.t.Fatal(err)
		}
		if tx.UnsignedTx.Fee != 0 || tx.UnsignedTx.Nonce != f.confirmed ||
			tx.UnsignedTx.Payload.Type != pb.PayloadType_SUBSCRIBE_TYPE {
			f.t.Fatal("expected a zero-fee subscription at the current nonce")
		}
		if err := tx.VerifySignature(); err != nil {
			f.t.Fatal(err)
		}
		var subscription pb.Subscribe
		if err := proto.Unmarshal(tx.UnsignedTx.Payload.Data, &subscription); err != nil {
			f.t.Fatal(err)
		}
		if subscription.Identifier != "" || len(subscription.Meta) != 0 || len(subscription.Subscriber) != 32 {
			f.t.Fatal("subscription contains unexpected fields")
		}
		if f.lost {
			hash := tx.Hash()
			f.hash = hex.EncodeToString(hash.ToArray())
			f.lastSigned = params["tx"]
			f.lost = false
			return errors.New("response lost")
		}
		if f.lastSigned != "" && params["tx"] != f.lastSigned {
			f.t.Fatal("retry changed the reserved transaction")
		}
		f.lastSigned = ""
		f.queued = &subscription
		hash := tx.Hash()
		f.hash = hex.EncodeToString(hash.ToArray())
		*out.(*string) = hex.EncodeToString(hash.ToArray())
	default:
		f.t.Fatal("unexpected RPC method", method)
	}
	return nil
}

// mine puts the last transaction in a block.
func (f *fixture) mine(w window) {
	if f.included == nil {
		f.included = make(map[string]uint64)
	}
	f.included[f.hash] = f.confirmed
	f.height++
	f.confirmed++
	f.expires[w.topic] = f.height + w.blocks
	f.queued, f.lastSigned = nil, ""
}

func uintText(value uint32) string {
	b, _ := json.Marshal(value)
	return string(b)
}

func TestCheckInRetriesWithoutChangingTransactionAndRenewsEachWindow(t *testing.T) {
	dir := t.TempDir()
	now := time.Date(2026, 11, 22, 0, 0, 0, 0, time.UTC)
	chain := &fixture{t: t, height: 10000, lost: true, expires: make(map[string]uint32)}
	run := func() {
		t.Helper()
		if err := checkIn(context.Background(), chain, dir, now); err != nil {
			t.Fatal(err)
		}
	}
	if err := checkIn(context.Background(), chain, dir, now); err == nil {
		t.Fatal("expected lost response")
	}
	now = now.Add(time.Minute)
	for i, window := range windows {
		run()
		if chain.queued == nil || chain.queued.Topic != window.topic || chain.queued.Duration != window.blocks {
			t.Fatalf("expected the fixed window %s", window.topic)
		}
		run()
		if chain.attempts != i+2 {
			t.Fatal("submitted again while a transaction is pending")
		}
		chain.mine(window)
	}
	run()
	now = now.Add(30 * time.Minute)
	run()
	if chain.attempts != 4 {
		t.Fatal("submitted again after confirmation")
	}
	if mode, err := os.Stat(filepath.Join(dir, "seed")); err != nil || mode.Mode().Perm() != 0600 {
		t.Fatal("statistics identity permissions", err)
	}
	now = now.Add(24 * time.Hour)
	chain.height += blocksPerDay + 1
	run()
	if chain.queued == nil || chain.queued.Topic != windows[0].topic || chain.attempts != 5 {
		t.Fatal("did not renew after one day of blocks")
	}
}

type harness struct {
	*testing.T
	dir   string
	now   time.Time
	chain *fixture
}

func newHarness(t *testing.T) *harness {
	return &harness{t, t.TempDir(), time.Date(2026, 12, 23, 0, 0, 0, 0, time.UTC),
		&fixture{t: t, height: 10000, expires: make(map[string]uint32)}}
}

// Deliver a real synthetic response after the stop notification, even if
// the underlying transport would normally abort on a cancelled context.
type stopAtReply struct {
	*fixture
	method string
	cancel context.CancelFunc
}

func (s stopAtReply) call(ctx context.Context, method string, params map[string]string, out any) error {
	err := s.fixture.call(ctx, method, params, out)
	if method == s.method {
		s.cancel()
	}
	return err
}

func TestStopBeforeOrDuringLookupCannotStartSubmission(t *testing.T) {
	for _, method := range []string{"before", "getnoncebyaddr", "getsubscription"} {
		t.Run(method, func(t *testing.T) {
			h := newHarness(t)
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			if method == "before" {
				cancel()
			}
			err := checkIn(ctx, stopAtReply{h.chain, method, cancel}, h.dir, h.now)
			if !errors.Is(err, context.Canceled) || h.chain.attempts != 0 {
				t.Fatalf("stop left work running: %v, calls %v", err, h.chain.calls)
			}
			if method == "before" {
				files, err := os.ReadDir(h.dir)
				if err != nil || len(files) != 0 || len(h.chain.calls) != 0 {
					t.Fatal("a stopped run must not create an identity or call the node")
				}
			} else if calls := h.chain.calls; len(calls) == 0 || calls[len(calls)-1] != method {
				t.Fatalf("unexpected requests after stop: %v", calls)
			}
			if _, err := os.Stat(filepath.Join(h.dir, "state.json")); !errors.Is(err, os.ErrNotExist) {
				t.Fatal("late lookup created a renewal checkpoint")
			}
		})
	}
}

func TestStopIgnoresLateSubmissionAndConfirmationButRetainsOriginalCheckpoint(t *testing.T) {
	h := newHarness(t)
	runUntil := func(method string) {
		t.Helper()
		ctx, cancel := context.WithCancel(context.Background())
		defer cancel()
		h.chain.calls = nil
		err := checkIn(ctx, stopAtReply{h.chain, method, cancel}, h.dir, h.now)
		if !errors.Is(err, context.Canceled) || h.chain.attempts != 1 ||
			len(h.chain.calls) == 0 || h.chain.calls[len(h.chain.calls)-1] != method {
			t.Fatalf("unexpected cancellation: %v, calls %v", err, h.chain.calls)
		}
	}
	runUntil("sendrawtransaction")
	first := h.state()
	if first.Result != unknown || first.Pending == nil || first.Pending.Hash != h.chain.hash ||
		first.Pending.Attempts != 1 || first.Pending.Nonce != h.chain.confirmed {
		t.Fatal("missing original submission checkpoint")
	}
	h.chain.mine(windows[0])
	h.now = h.now.Add(time.Minute)
	runUntil("gettransaction")
	second := h.state()
	if second.Pending == nil || *second.Pending != *first.Pending || second.Result != unknown {
		t.Fatal("a late confirmation changed the pending transaction")
	}
	for _, w := range windows {
		h.chain.expires[w.topic] = h.chain.height + w.blocks
	}
	done := h.step(confirmed, false, 1)
	if done.Pending != nil || len(h.chain.calls) < 2 || h.chain.calls[1] != "gettransaction" {
		t.Fatal("restart did not reconcile the original transaction first")
	}
}

func (h *harness) state() reportState {
	h.Helper()
	raw, err := readFile(filepath.Join(h.dir, "state.json"), 512)
	if err != nil {
		h.Fatal(err)
	}
	var s reportState
	if err := json.Unmarshal(raw, &s); err != nil {
		h.Fatal(err)
	}
	return s
}

// step runs once and checks the recorded result and the total submissions.
func (h *harness) step(result string, failed bool, attempts int) reportState {
	h.Helper()
	h.now = h.now.Add(time.Minute)
	h.chain.calls = nil
	err := checkIn(context.Background(), h.chain, h.dir, h.now)
	s := h.state()
	if (err != nil) != failed || s.Result != result || h.chain.attempts != attempts {
		h.Fatalf("got %q, error %v, %d submissions; want %q, failed %v, %d",
			s.Result, err, h.chain.attempts, result, failed, attempts)
	}
	return s
}

func TestEachOutcomeIsDistinguished(t *testing.T) {
	h := newHarness(t)
	h.chain.down = "getnoncebyaddr"
	first := h.step(unavailable, true, 0)
	if first.Pending != nil {
		t.Fatal("reserved a transaction without a node")
	}
	info, _ := os.Stat(filepath.Join(h.dir, "state.json"))
	if again := h.step(unavailable, true, 0); !again.Since.Equal(first.Since) {
		t.Fatal("an ongoing outage changed its start")
	}
	if later, _ := os.Stat(filepath.Join(h.dir, "state.json")); !os.SameFile(info, later) {
		t.Fatal("an ongoing outage rewrote the state")
	}

	// The reply is lost: the outcome is open, and the exact transaction is kept.
	h.chain.down, h.chain.lost = "", true
	lost := h.step(unknown, true, 1)
	if lost.Pending == nil || lost.Pending.Hash != h.chain.hash {
		t.Fatal("original transaction was not recorded")
	}
	// Losing the node again must not forget it or turn it into a failure.
	h.chain.down = "gettransaction"
	if s := h.step(unavailable, true, 1); s.Pending == nil || *s.Pending != *lost.Pending {
		t.Fatal("outage changed the original transaction")
	}
	// It did reach the chain. Recovery finds it and does not send it again.
	h.chain.down = ""
	h.chain.mine(windows[0])
	hash := h.chain.hash
	s := h.step(submitted, false, 2)
	if h.chain.calls[1] != "gettransaction" || s.Pending.Window != 1 || s.Pending.Hash == hash {
		t.Fatal("recovery did not check the original transaction first", h.chain.calls)
	}
	h.step(submitted, false, 2)
	h.chain.mine(windows[1])
	h.step(submitted, false, 3)
	h.chain.mine(windows[2])
	if s := h.step(confirmed, false, 3); s.Pending != nil || s.CheckedAt.IsZero() {
		t.Fatal("completed renewal left work behind")
	}
}

func TestOriginalIsResentUnchangedOnlyWhileItsNonceIsFree(t *testing.T) {
	h := newHarness(t)
	h.chain.lost = true
	lost := h.step(unknown, true, 1)
	// The fixture rejects a retry that differs from the lost transaction.
	if s := h.step(submitted, false, 2); s.Pending.Hash != lost.Pending.Hash {
		t.Fatal("retry replaced the original transaction")
	}
	// The pool dropped it, for example after the node restarted.
	h.chain.queued = nil
	h.step(unknown, false, 2)
	if s := h.step(submitted, false, 3); s.Pending.Hash != lost.Pending.Hash {
		t.Fatal("resubmission replaced the original transaction")
	}
}

func TestLaggingNodesNeverCauseAnotherTransaction(t *testing.T) {
	h := newHarness(t)
	h.chain.confirmed = 5
	h.step(submitted, false, 1)
	h.chain.queued = nil
	h.chain.confirmed = 4
	h.step(unavailable, true, 1)
	// The transaction is visible before the nonce advances.
	h.chain.confirmed = 5
	h.chain.included = map[string]uint64{h.chain.hash: 5}
	if s := h.step(confirmed, false, 1); s.Pending == nil {
		t.Fatal("released the nonce too early")
	}
	// A node that answers with some other transaction proves nothing.
	h.chain.included[h.chain.hash] = 6
	h.step(unavailable, true, 1)
}

func TestSpentNonceWithoutTheOriginalWaitsBeforeRenewing(t *testing.T) {
	h := newHarness(t)
	h.step(submitted, false, 1)
	h.chain.queued = nil
	h.chain.confirmed++
	original := h.state().Pending.Hash
	if s := h.step(unknown, false, 1); s.Pending.Hash != original || s.Pending.Missing != h.chain.height {
		t.Fatal("lost the original transaction")
	}
	h.chain.height += missingBlocks - 1
	h.step(unknown, false, 1)
	h.chain.height++
	if s := h.step(submitted, false, 2); s.Pending.Hash == original || s.Pending.Missing != 0 {
		t.Fatal("did not renew after the wait")
	}
	// A pruned transaction is accepted by its effect on the subscription.
	h.chain.queued = nil
	h.chain.confirmed++
	h.chain.expires[windows[0].topic] = h.chain.height + windows[0].blocks
	if s := h.step(submitted, false, 3); s.Pending.Window != 1 {
		t.Fatal("ignored a renewed subscription")
	}
}

func TestStateFromAndForThePreviousRelease(t *testing.T) {
	h := newHarness(t)
	h.chain.lost = true
	h.step(unknown, true, 1)
	path := filepath.Join(h.dir, "state.json")
	if err := os.WriteFile(path, []byte(`{"pending":{"window":0,"nonce":0},"checked_at":"0001-01-01T00:00:00Z"}`), 0600); err != nil {
		t.Fatal(err)
	}
	if s := h.step(submitted, false, 2); s.Pending.Hash != h.chain.hash {
		t.Fatal("old reservation was not completed")
	}
	// Never submit a different transaction in place of the recorded one.
	s := h.state()
	s.Pending.Hash = strings.Repeat("a", 64)
	h.chain.queued = nil
	if err := saveState(path, s); err != nil {
		t.Fatal(err)
	}
	h.step(unknown, true, 2)

	at := time.Date(2026, 12, 23, 1, 2, 3, 123456789, time.FixedZone("", 8*3600))
	body, _ := json.Marshal(reportState{CheckedAt: at, Since: at, Result: unavailable,
		Pending: &pending{Window: 2, Nonce: ^uint64(0), Hash: strings.Repeat("a", 64), Missing: ^uint32(0), Attempts: maxAttempts, LastAttempt: at}})
	if len(body) > 512 {
		t.Fatal("previous release cannot read the state", len(body))
	}
}

func TestUnrecordedQueuedTransactionIsUnknownAndNeverSubmitsOver(t *testing.T) {
	h := newHarness(t)
	h.chain.queued = new(pb.Subscribe)
	h.step(unknown, false, 0)
}

func TestLostReplyBackoffSurvivesRestartAndRollbackWithoutLosingConfirmation(t *testing.T) {
	h := newHarness(t)
	h.chain.beforeSend = func() {
		s := h.state()
		if s.Result != unknown || s.Pending == nil || int(s.Pending.Attempts) != h.chain.attempts+1 ||
			!s.Pending.LastAttempt.Equal(h.now) || s.Pending.Hash == "" {
			t.Fatal("submission before durable reservation")
		}
	}
	h.chain.lost = true
	first := h.step(unknown, true, 1)
	start := h.now
	// Each step reopens the persisted state. A past timestamp cannot speed
	// up a retry or discard the reservation.
	h.now = start.Add(-time.Hour)
	if s := h.step(unknown, false, 1); *s.Pending != *first.Pending {
		t.Fatal("rollback changed the pending transaction")
	}
	h.now = start
	for minute, attempts := range []int{2, 2, 3, 3, 3, 3, 4, 4, 4} {
		h.chain.lost = true
		s := h.step(unknown, attempts > h.chain.attempts, attempts)
		if int(s.Pending.Attempts) != attempts || s.Pending.Hash != first.Pending.Hash ||
			!s.Since.Equal(first.Since) || h.chain.calls[1] != "gettransaction" {
			t.Fatal("retry lost the original reservation", minute, h.chain.calls)
		}
	}
	h.now = start.Add(24 * time.Hour)
	h.step(unknown, false, 4)
	h.chain.beforeSend = nil
	h.chain.mine(windows[0])
	h.chain.lost = false
	if s := h.step(submitted, false, 5); s.Pending.Window != 1 || s.Pending.Attempts != 1 {
		t.Fatal("late confirmation did not release the original reservation")
	}
}

func TestRollbackCannotBypassCompletedCheckCooldown(t *testing.T) {
	h := newHarness(t)
	for _, w := range windows {
		h.chain.expires[w.topic] = h.chain.height + w.blocks
	}
	done := h.step(confirmed, false, 0)
	h.chain.height += blocksPerDay + 1
	h.now = h.now.Add(-time.Hour)
	if s := h.step(confirmed, false, 0); !s.CheckedAt.Equal(done.CheckedAt) || len(h.chain.calls) != 0 {
		t.Fatal("rollback triggered a new check-in")
	}
	h.now = done.CheckedAt.Add(time.Hour)
	h.step(submitted, false, 1)
}
