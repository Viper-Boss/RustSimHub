// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func controlFixture(t *testing.T) string {
	t.Helper()
	path := t.TempDir()
	if err := os.Chmod(path, 0711); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestDisabledOrInvalidControlHasNoSignerStateOrCalls(t *testing.T) {
	h := newHarness(t)
	uid := uint32(os.Geteuid())
	path := controlFixture(t)
	link := filepath.Join(t.TempDir(), "alias")
	if err := os.Symlink(path, link); err != nil {
		t.Fatal(err)
	}
	deny := func(dir string, owner uint32, want error) {
		t.Helper()
		err := checkInIfAllowed(context.Background(), h.chain, h.dir, h.now, dir, owner)
		if !errors.Is(err, want) {
			t.Fatalf("control unexpectedly allowed work: %v", err)
		}
		if files, err := os.ReadDir(h.dir); err != nil || len(files) != 0 || len(h.chain.calls) != 0 {
			t.Fatal("blocked control created identity, changed state or queried node")
		}
	}
	deny(filepath.Join(path, "missing"), uid, errControl)
	deny(t.TempDir(), uid, errControl)
	deny(link, uid, errControl)
	deny(path, uid+1, errControl)
	if err := os.Symlink("missing", filepath.Join(path, "disabled")); err != nil {
		t.Fatal(err)
	}
	deny(path, uid, context.Canceled)
}

func TestOwnerStopWhileLookingUpOrSendingPreservesCheckpointAndPreventsRetries(t *testing.T) {
	for _, method := range []string{"getnoncebyaddr", "getsubscription", "sendrawtransaction"} {
		t.Run(method, func(t *testing.T) {
			h := newHarness(t)
			path := controlFixture(t)
			stop := filepath.Join(path, "disabled")
			run := func(c chainReader) error {
				return checkInIfAllowed(context.Background(), c, h.dir, h.now, path, uint32(os.Geteuid()))
			}
			err := run(stopAtReply{h.chain, method, func() {
				if err := os.WriteFile(stop, nil, 0600); err != nil {
					t.Fatal(err)
				}
			}})
			calls := len(h.chain.calls)
			if !errors.Is(err, context.Canceled) || calls == 0 || h.chain.calls[calls-1] != method {
				t.Fatalf("continued after stop: %v, %v", err, h.chain.calls)
			}
			h.now = h.now.Add(24 * time.Hour)
			if !errors.Is(run(h.chain), context.Canceled) || len(h.chain.calls) != calls {
				t.Fatal("timer restarted against disabled control")
			}
			if method != "sendrawtransaction" {
				if h.chain.attempts != 0 {
					t.Fatal("submitted after lookup was cancelled")
				}
				return
			}
			state := h.state()
			if state.Result != unknown || state.Pending == nil || state.Pending.Hash != h.chain.hash || state.Pending.Attempts != 1 {
				t.Fatal("lost the pre-send checkpoint")
			}
			if err := os.Remove(stop); err != nil {
				t.Fatal(err)
			}
			h.chain.calls = nil
			if err := run(h.chain); err != nil || h.chain.attempts != 1 || len(h.chain.calls) < 2 ||
				h.chain.calls[1] != "gettransaction" || h.state().Pending.Hash != state.Pending.Hash {
				t.Fatalf("reenabling did not reconcile the original: %v, %v", err, h.chain.calls)
			}
		})
	}
}

type stalledCall struct{ stop string }

func (s stalledCall) call(ctx context.Context, _ string, _ map[string]string, _ any) error {
	if err := os.WriteFile(s.stop, nil, 0600); err != nil {
		return err
	}
	<-ctx.Done()
	return ctx.Err()
}

func TestOwnerStopCancelsOutstandingRequest(t *testing.T) {
	h := newHarness(t)
	path := controlFixture(t)
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	c := stalledCall{filepath.Join(path, "disabled")}
	err := checkInIfAllowed(ctx, c, h.dir, h.now, path, uint32(os.Geteuid()))
	if !errors.Is(err, context.Canceled) || ctx.Err() != nil {
		t.Fatalf("request not cancelled by control: %v, %v", err, ctx.Err())
	}
}
