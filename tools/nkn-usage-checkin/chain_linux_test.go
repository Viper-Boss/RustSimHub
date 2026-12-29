// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
)

type replyWith func(*http.Request) (int, string, error)

func (f replyWith) RoundTrip(r *http.Request) (*http.Response, error) {
	status, body, err := f(r)
	if err != nil {
		return nil, err
	}
	return &http.Response{StatusCode: status, Header: http.Header{}, Request: r,
		Body: io.NopCloser(strings.NewReader(body))}, nil
}

// Only an explicit refusal by the node may mean "not in a block".
func TestMissingOrBrokenRepliesNeverMeanNotIncluded(t *testing.T) {
	hash := strings.Repeat("ab", 32)
	envelope := `{"jsonrpc":"2.0","id":"` + requestID + `",`
	for name, c := range map[string]struct {
		status int
		body   string
		err    error
		found  bool
		failed bool
	}{
		"included":      {200, envelope + `"result":{"hash":"` + hash + `","nonce":7,"txType":"SUBSCRIBE_TYPE"}}`, nil, true, false},
		"unknown":       {200, envelope + `"error":{"code":-44001,"message":"x"}}`, nil, false, false},
		"other error":   {200, envelope + `"error":{"code":-45001}}`, nil, false, false},
		"other nonce":   {200, envelope + `"result":{"hash":"` + hash + `","nonce":8}}`, nil, false, true},
		"other hash":    {200, envelope + `"result":{"hash":"` + strings.Repeat("cd", 32) + `","nonce":7}}`, nil, false, true},
		"no result":     {200, envelope + `"result":null}`, nil, false, true},
		"other request": {200, `{"jsonrpc":"2.0","id":"x","error":{"code":-44001}}`, nil, false, true},
		"web page":      {200, `<html>`, nil, false, true},
		"HTTP error":    {502, envelope + `"error":{"code":-44001}}`, nil, false, true},
		"unreachable":   {0, "", errors.New("no route"), false, true},
		"timeout":       {0, "", context.DeadlineExceeded, false, true},
	} {
		t.Run(name, func(t *testing.T) {
			chain := &rpcChain{client: &http.Client{Transport: replyWith(func(*http.Request) (int, string, error) {
				return c.status, c.body, c.err
			})}}
			found, err := included(context.Background(), chain, pending{Nonce: 7, Hash: hash})
			if found != c.found || (err != nil) != c.failed {
				t.Fatalf("got %v, %v", found, err)
			}
		})
	}
}
