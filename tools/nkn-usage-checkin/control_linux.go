// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"syscall"
	"time"
)

const (
	controlDir = "/run/rustsimhub-usage-control"
	coreUID    = 986
)

var errControl = errors.New("statistics control unavailable")

// The systemd mount exposes only a Core-owned directory. The dynamic helper
// user can test a known name but cannot list, read or alter its contents.
func controlSnapshot(path string, owner uint32) (os.FileInfo, error) {
	info, err := os.Lstat(path)
	if err != nil || info.Mode() != os.ModeDir|0711 {
		return nil, errControl
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok || stat.Uid != owner {
		return nil, errControl
	}
	if _, err = os.Lstat(filepath.Join(path, "disabled")); err == nil {
		return nil, context.Canceled
	} else if !errors.Is(err, os.ErrNotExist) {
		return nil, errControl
	}
	return info, nil
}

type controlledChain struct {
	chainReader
	allowed func() bool
}

func (c controlledChain) call(ctx context.Context, method string, params map[string]string, out any) error {
	if !c.allowed() {
		return context.Canceled
	}
	err := c.chainReader.call(ctx, method, params, out)
	if !c.allowed() {
		return context.Canceled
	}
	return err
}

func checkInIfAllowed(parent context.Context, chain chainReader, dir string, now time.Time, path string, owner uint32) error {
	start, err := controlSnapshot(path, owner)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(parent)
	allowed := func() bool {
		current, err := controlSnapshot(path, owner)
		// An already resumed installation starts a fresh run. Do not let
		// an old request proceed across an observed change of the directory.
		if err != nil || !os.SameFile(start, current) || !start.ModTime().Equal(current.ModTime()) {
			cancel()
		}
		return ctx.Err() == nil
	}
	// Also interrupt a stuck DNS/HTTP request. No watcher survives this
	// oneshot. Every RPC, including sendrawtransaction, checks synchronously.
	done := make(chan struct{})
	go func() {
		defer close(done)
		ticker := time.NewTicker(100 * time.Millisecond)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				if !allowed() {
					return
				}
			}
		}
	}()
	defer func() { cancel(); <-done }()
	return checkIn(ctx, controlledChain{chain, allowed}, dir, now)
}
