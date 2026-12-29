// SPDX-License-Identifier: AGPL-3.0-only

// Report one installation using an independent, zero-fee NKN wallet.
// The renewal and count model follows NKNGuard pkg/usagestats (AGPL-3.0).
package main

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"reflect"
	"syscall"
	"time"

	nkn "github.com/nknorg/nkn-sdk-go"
	"github.com/nknorg/nkn/v2/transaction"
)

type window struct {
	topic  string
	blocks uint32
}

var windows = [...]window{
	{"rustsimhub-usage-v1-24h", 8640},
	{"rustsimhub-usage-v1-30d", 133920},
	{"rustsimhub-usage-v1-90d", 393120},
}

const blocksPerDay = 4320

// Blocks to wait before giving up on a transaction whose nonce is spent but
// which the node cannot show, about ten minutes. Nodes behind one address can
// differ by a few blocks.
const missingBlocks = 30

// One initial attempt, then at most three retries after 1, 2 and 4 minutes.
// Even when the budget is exhausted the timer keeps checking the original.
const maxAttempts = 4

// The four results a maintainer can tell apart in state.json and the journal.
const (
	unavailable = "node_unavailable" // no usable answer; says nothing about the chain
	submitted   = "submitted"        // held by the node, not yet in a block
	confirmed   = "confirmed"        // in a block, or every window is current
	unknown     = "unknown"          // may or may not have reached the chain
)

type pending struct {
	Window int    `json:"window"`
	Nonce  uint64 `json:"nonce"`
	Hash   string `json:"hash,omitempty"`
	// Missing is the height at which the nonce was first seen spent without the
	// transaction being visible.
	Missing     uint32    `json:"missing,omitempty"`
	Attempts    uint8     `json:"attempts,omitempty"`
	LastAttempt time.Time `json:"last_attempt,omitzero"`
}

// The file must stay readable by the previous release, which allows 512 bytes.
type reportState struct {
	Pending   *pending  `json:"pending,omitempty"`
	CheckedAt time.Time `json:"checked_at,omitempty"`
	Result    string    `json:"result,omitempty"`
	Since     time.Time `json:"since,omitempty"`
}

type nonceStatus struct {
	Confirmed *uint64 `json:"nonce"`
	Queued    *uint64 `json:"nonceInTxPool"`
	Height    uint32  `json:"currentHeight"`
}

// rpcError is an explicit refusal by the node, unlike a missing or broken reply.
type rpcError struct {
	method string
	code   int
}

func (e *rpcError) Error() string {
	return fmt.Sprintf("statistics %s rejected by NKN (code %d)", e.method, e.code)
}

type chainReader interface {
	call(context.Context, string, map[string]string, any) error
}

func main() {
	dir := os.Getenv("STATE_DIRECTORY")
	if len(os.Args) != 1 || !filepath.IsAbs(dir) {
		log.Fatal("statistics require a systemd state directory")
	}
	run, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	ctx, cancel := context.WithTimeout(run, 35*time.Second)
	defer cancel()
	if err := checkInIfAllowed(ctx, newChain(), dir, time.Now(), controlDir, coreUID); err != nil && !errors.Is(err, context.Canceled) {
		log.Fatal(err)
	}
}

// A transport may finish concurrently with shutdown. Do not let its late
// reply start another request or replace the durable pending transaction.
func rpc(ctx context.Context, chain chainReader, method string, params map[string]string, out any) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	err := chain.call(ctx, method, params, out)
	if stopped := ctx.Err(); stopped != nil {
		return stopped
	}
	return err
}

func checkIn(ctx context.Context, chain chainReader, dir string, now time.Time) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	statePath := filepath.Join(dir, "state.json")
	var state reportState
	if raw, err := readFile(statePath, 512); err == nil {
		if json.Unmarshal(raw, &state) != nil || state.Pending != nil &&
			(state.Pending.Window < 0 || state.Pending.Window >= len(windows)) {
			return errors.New("invalid statistics renewal state")
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if state.Pending == nil && now.Sub(state.CheckedAt) < time.Hour {
		return nil
	}

	seedPath := filepath.Join(dir, "seed")
	seed, err := readFile(seedPath, 32)
	if errors.Is(err, os.ErrNotExist) {
		if state.Pending != nil || !state.CheckedAt.IsZero() {
			return errors.New("statistics identity is missing")
		}
		seed = make([]byte, 32)
		if _, err = rand.Read(seed); err != nil {
			return err
		}
		if err = saveFile(seedPath, seed); err != nil {
			return err
		}
	}
	if err != nil || len(seed) != 32 {
		return errors.New("invalid statistics identity")
	}
	defer clear(seed)

	account, err := nkn.NewAccount(seed)
	if err != nil {
		return errors.New("unable to load statistics identity")
	}
	wallet, err := nkn.NewWallet(account, nil)
	if err != nil {
		return errors.New("unable to initialize statistics signer")
	}

	before := state
	if state.Pending != nil {
		saved := *state.Pending
		before.Pending = &saved
	}
	result, runErr := renew(ctx, chain, wallet, account, &state, now, func() error {
		if err := ctx.Err(); err != nil {
			return err
		}
		return saveState(statePath, state)
	})
	if errors.Is(ctx.Err(), context.Canceled) {
		// A submission may already have reached the node. Keep its pre-send
		// checkpoint for reconciliation after an explicit restart.
		return context.Canceled
	}
	if result == "" {
		return runErr
	}
	if state.Result != result {
		state.Result, state.Since = result, now
		log.Printf("statistics result is now %s", result)
	}
	// An outage repeats every minute; write only what changed.
	if !reflect.DeepEqual(state, before) {
		if err := saveState(statePath, state); err != nil {
			return err
		}
	}
	return runErr
}

// renew advances the renewal by at most one transaction. An empty result means
// a local failure that says nothing about the node or the chain.
func renew(ctx context.Context, chain chainReader, wallet *nkn.Wallet, account *nkn.Account,
	state *reportState, now time.Time, save func() error) (string, error) {
	// Check the reservation before contacting a node. A nonce or receipt
	// for another identity or topic must never release the pending slot.
	if p := state.Pending; p != nil {
		tx, err := reservation(account.PubKey(), *p)
		if err != nil {
			return "", err
		}
		hash := tx.Hash()
		expected := hex.EncodeToString(hash.ToArray())
		if p.Hash == "" && p.Attempts == 0 && p.LastAttempt.IsZero() && p.Missing == 0 {
			// Legacy reservations predate the stored transaction hash.
			p.Hash = expected
		}
		if p.Hash != expected {
			return unknown, errors.New("statistics reservation does not match the local identity and window")
		}
	}
	var nonce nonceStatus
	if err := rpc(ctx, chain, "getnoncebyaddr", map[string]string{"address": account.WalletAddress()}, &nonce); err != nil {
		return unavailable, err
	}
	if nonce.Confirmed == nil || nonce.Queued == nil || nonce.Height == 0 || *nonce.Queued < *nonce.Confirmed {
		return unavailable, errors.New("invalid statistics nonce response")
	}
	subscriber := hex.EncodeToString(account.PubKey())

	if p := state.Pending; p != nil {
		// Always look for the original transaction before doing anything else.
		found, err := included(ctx, chain, *p)
		if err != nil {
			return unavailable, err
		}
		spent := *nonce.Confirmed > p.Nonce
		switch {
		case found && !spent:
			// The nonce answer is older than the transaction answer.
			return confirmed, nil
		case found:
		case *nonce.Confirmed < p.Nonce:
			return unavailable, errors.New("statistics node is behind the saved nonce")
		case spent:
			// The original can no longer enter a block. Accept its effect, or
			// wait for other nodes before renewing with a new transaction.
			current, err := subscribed(ctx, chain, windows[p.Window], subscriber, nonce.Height)
			if err != nil {
				return unavailable, err
			}
			if !current {
				if p.Missing == 0 || nonce.Height < p.Missing {
					p.Missing = nonce.Height
				}
				if nonce.Height-p.Missing < missingBlocks {
					return unknown, nil
				}
				log.Printf("statistics subscription for %s never took effect; renewing", windows[p.Window].topic)
			}
		case *nonce.Queued > p.Nonce:
			return submitted, nil
		}
		if spent {
			state.Pending = nil
		}
	}
	if *nonce.Queued != *nonce.Confirmed {
		// This identity has a queued transaction that was not recorded here.
		return unknown, nil
	}

	if state.Pending == nil {
		for i, window := range windows {
			current, err := subscribed(ctx, chain, window, subscriber, nonce.Height)
			if err != nil {
				return unavailable, err
			}
			if !current {
				state.Pending = &pending{Window: i, Nonce: *nonce.Confirmed}
				break
			}
		}
		if state.Pending == nil {
			state.CheckedAt = now
			return confirmed, nil
		}
	}

	p := state.Pending
	// Reconcile first, even during a clock rollback. A free nonce and an
	// absent transaction do not prove that the previous request failed.
	if p.Attempts >= maxAttempts || p.Attempts > 0 &&
		now.Sub(p.LastAttempt) < time.Minute<<(p.Attempts-1) {
		return unknown, nil
	}
	raw, hash, err := sign(wallet, account.PubKey(), *p)
	if err != nil {
		return "", err
	}
	if p.Hash != "" && p.Hash != hash {
		return unknown, errors.New("saved statistics transaction cannot be reproduced; not submitting another")
	}
	// Charge each attempt before I/O so restarts cannot reset the budget.
	p.Hash, p.LastAttempt = hash, now
	p.Attempts++
	if state.Result != unknown {
		state.Result, state.Since = unknown, now
	}
	if err := save(); err != nil {
		return "", err
	}
	var accepted string
	if err := rpc(ctx, chain, "sendrawtransaction", map[string]string{"tx": hex.EncodeToString(raw)}, &accepted); err != nil {
		return unknown, err
	}
	if accepted != hash {
		return unknown, errors.New("statistics transaction hash was not acknowledged")
	}
	log.Printf("statistics subscription submitted for %s", windows[p.Window].topic)
	return submitted, nil
}

// included reports whether the node shows this exact transaction in a block.
// NKN serves gettransaction from the ledger only, never from its pool.
func included(ctx context.Context, chain chainReader, p pending) (bool, error) {
	var tx struct {
		Hash  string  `json:"hash"`
		Nonce *uint64 `json:"nonce"`
	}
	err := rpc(ctx, chain, "gettransaction", map[string]string{"hash": p.Hash}, &tx)
	var rejected *rpcError
	// Only NKN's UNKNOWN_TRANSACTION permits reconciliation as absent.
	// A generic node refusal must not consume a submission attempt.
	if errors.As(err, &rejected) && rejected.method == "gettransaction" && rejected.code == -44001 {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if tx.Hash != p.Hash || tx.Nonce == nil || *tx.Nonce != p.Nonce {
		return false, errors.New("statistics node returned a different transaction")
	}
	return true, nil
}

// subscribed reports whether a window was renewed within the last day of blocks.
func subscribed(ctx context.Context, chain chainReader, w window, subscriber string, height uint32) (bool, error) {
	var result struct {
		ExpiresAt *uint32 `json:"expiresAt"`
	}
	if err := rpc(ctx, chain, "getsubscription", map[string]string{
		"topic": w.topic, "subscriber": subscriber,
	}, &result); err != nil {
		return false, err
	}
	if result.ExpiresAt == nil {
		return false, errors.New("invalid statistics subscription response")
	}
	return uint64(*result.ExpiresAt) >= uint64(height)+uint64(w.blocks-blocksPerDay), nil
}

func reservation(key []byte, p pending) (*transaction.Transaction, error) {
	window := windows[p.Window]
	tx, err := transaction.NewSubscribeTransaction(key, "", window.topic, window.blocks, "", p.Nonce, 0)
	if err != nil {
		return nil, errors.New("unable to prepare statistics subscription")
	}
	// A retry of the same reservation must reuse the exact transaction.
	tx.UnsignedTx.Attributes = nil
	return tx, nil
}

func sign(wallet *nkn.Wallet, key []byte, p pending) ([]byte, string, error) {
	tx, err := reservation(key, p)
	if err != nil {
		return nil, "", err
	}
	if err := wallet.SignTransaction(tx); err != nil {
		return nil, "", errors.New("unable to sign statistics subscription")
	}
	raw, err := tx.Marshal()
	if err != nil {
		return nil, "", errors.New("unable to encode statistics subscription")
	}
	hash := tx.Hash()
	return raw, hex.EncodeToString(hash.ToArray()), nil
}

func saveState(path string, state reportState) error {
	body, err := json.Marshal(state)
	if err != nil {
		return err
	}
	return saveFile(path, body)
}

func readFile(path string, limit int64) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if err != nil || int64(len(data)) > limit {
		return nil, fmt.Errorf("invalid statistics %s file", filepath.Base(path))
	}
	return data, nil
}

func saveFile(path string, data []byte) error {
	dir := filepath.Dir(path)
	file, err := os.CreateTemp(dir, ".statistics-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	defer file.Close()
	if _, err := file.Write(data); err != nil {
		return err
	}
	if err := file.Sync(); err != nil {
		return err
	}
	if err := file.Close(); err != nil {
		return err
	}
	if err := os.Rename(file.Name(), path); err != nil {
		return err
	}
	parent, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer parent.Close()
	return parent.Sync()
}
