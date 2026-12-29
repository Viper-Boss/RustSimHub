// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestPendingIsBoundBeforeAnyNodeLookup(t *testing.T) {
	for _, change := range []string{"window", "identity", "nonce", "hash removed"} {
		t.Run(change, func(t *testing.T) {
			h := newHarness(t)
			s := h.step(submitted, false, 1)
			h.chain.mine(windows[0])
			switch change {
			case "window":
				s.Pending.Window = 1
			case "identity":
				if err := os.WriteFile(filepath.Join(h.dir, "seed"), make([]byte, 32), 0600); err != nil {
					t.Fatal(err)
				}
			case "nonce":
				s.Pending.Nonce++
			case "hash removed":
				s.Pending.Hash = ""
			}
			if err := saveState(filepath.Join(h.dir, "state.json"), s); err != nil {
				t.Fatal(err)
			}
			got := h.step(unknown, true, 1)
			if len(h.chain.calls) != 0 || got.Pending == nil || *got.Pending != *s.Pending {
				t.Fatal("mismatched checkpoint used or replaced")
			}
		})
	}
}

type lookupDenied struct{ *fixture }

func (d lookupDenied) call(ctx context.Context, method string, params map[string]string, out any) error {
	if method == "gettransaction" {
		return &rpcError{method: method, code: -32603}
	}
	return d.fixture.call(ctx, method, params, out)
}

func TestRefusedConfirmationDoesNotBecomeAbsent(t *testing.T) {
	h := newHarness(t)
	h.chain.lost = true
	original := h.step(unknown, true, 1)
	if err := checkIn(context.Background(), lookupDenied{h.chain}, h.dir, h.now.Add(2*time.Hour)); err == nil {
		t.Fatal("lookup failed")
	}
	s := h.state()
	if s.Result != unavailable || s.Pending == nil || *s.Pending != *original.Pending || h.chain.attempts != 1 {
		t.Fatal("refusal consumed an attempt or replaced reservation")
	}
}

func TestEveryWindowExpiresIndependently(t *testing.T) {
	for i, w := range windows {
		t.Run(w.topic, func(t *testing.T) {
			h := newHarness(t)
			for _, other := range windows {
				h.chain.expires[other.topic] = h.chain.height + other.blocks
			}
			h.chain.expires[w.topic] = h.chain.height + w.blocks - blocksPerDay
			h.step(confirmed, false, 0)
			h.now = h.now.Add(time.Hour)
			h.chain.height++
			h.chain.down = "getsubscription"
			h.step(unavailable, true, 0)
			h.chain.down = ""
			s := h.step(submitted, false, 1)
			if s.Pending == nil || s.Pending.Window != i || h.chain.queued.Topic != w.topic || h.chain.queued.Duration != w.blocks {
				t.Fatal("renewed wrong window")
			}
		})
	}
}
