//go:build nkn_sdk_candidate

// SPDX-License-Identifier: AGPL-3.0-only
package managed

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Viper-Boss/RustSimHub/tools/nkn-engine/bridge"
	"github.com/Viper-Boss/RustSimHub/tools/nkn-engine/sdkstatus"
	"github.com/gorilla/websocket"
	sdk "github.com/nknorg/nkn-sdk-go"
	"github.com/nknorg/nkngomobile"
	"golang.org/x/sys/unix"
)

// The SDK, scoped HTTP/WebSocket dialer, TCP_INFO, source and bridge schema
// are real. Only the isolated loopback node and launch are synthetic.
func TestManagedStatusFromRegisteredNodeDoesNotProbeOrDiscloseIt(t *testing.T) {
	var requests atomic.Uint32
	node := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.Method == http.MethodPost {
			var req struct{ Method string }
			if json.NewDecoder(io.LimitReader(r.Body, 4096)).Decode(&req) != nil {
				w.WriteHeader(400)
				return
			}
			result := map[string]string{"syncState": "PERSIST_FINISHED"}
			if req.Method == "getwsaddr" {
				result = map[string]string{"addr": r.Host, "rpcAddr": r.Host, "pubkey": strings.Repeat("11", 32), "id": strings.Repeat("22", 32)}
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"result": result})
			return
		}
		ws, err := (&websocket.Upgrader{}).Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer ws.Close()
		_ = ws.WriteJSON(map[string]any{"Action": "setClient", "Error": 0, "Result": map[string]string{"sigChainBlockHash": strings.Repeat("33", 32)}})
		for {
			if _, _, err := ws.ReadMessage(); err != nil {
				return
			}
		}
	}))
	defer node.Close()
	d := a2Dialer(t, node.URL)
	account, err := sdk.NewAccount(make([]byte, 32))
	if err != nil {
		t.Fatal(err)
	}
	client, err := sdk.NewClient(account, "", &sdk.ClientConfig{
		ManagedMode: true, SeedRPCServerAddr: nkngomobile.NewStringArray(node.URL),
		HttpDialContext: d.httpDial, WsDialContext: d.wsDial,
		MsgChanLen: 4, ConnectRetries: 1, RPCConcurrency: 1, RPCTimeout: 1000, WsHandshakeTimeout: 1000, WsWriteTimeout: 1000,
		ResolverTimeout: 1000, MsgCacheExpiration: 1000, MsgCacheCleanupInterval: 1000,
	})
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	defer d.close()
	select {
	case n := <-client.OnConnect.C:
		if n == nil {
			t.Fatal("missing registration")
		}
	case <-time.After(2 * time.Second):
		t.Fatal("SDK registration timeout")
	}
	s, err := sdkstatus.Attach(client, 7)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Retire()
	owned := ownedSource{source: s, lease: d.lease, transport: d}
	before := requests.Load()
	for i := uint32(1); i <= 2; i++ {
		status, err := owned.Read(context.Background(), i)
		if err != nil || !bridge.ValidStatus(status, i) || status.Path != "relay" || status.DHT != "unknown" ||
			status.Service != "unknown" || status.Enabled != "unknown" || status.Generation != 7 ||
			status.Peers == nil || *status.Peers != 1 || status.RTT == nil || *status.RTT == 0 ||
			status.LastError != nil || requests.Load() != before || d.wsAttempts.Load() != 1 {
			t.Fatal("missing node evidence or active probe", status, err)
		}
		for _, total := range []*string{status.RX, status.TX} {
			if total == nil || *total == "0" {
				t.Fatal("missing initial WebSocket traffic")
			}
		}
		raw, _ := json.Marshal(status)
		if strings.Contains(string(raw), "127.0.0.1") || strings.Contains(string(raw), strings.Repeat("11", 32)) {
			t.Fatal("node details disclosed")
		}
	}
	d.lease.Close()
	if _, err := owned.Read(context.Background(), 3); err == nil {
		t.Fatal("retired lease exposed status")
	}
}

func TestNodeTrafficIsExactAndStopsWithTheOriginalSocket(t *testing.T) {
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	d := a2Dialer(t, "")
	status := bridge.Status{Path: "unknown", DHT: "unknown"}
	d.observe(&status)
	if status.RX != nil || status.RTT != nil || status.Peers != nil || status.Path != "unknown" {
		t.Fatal("unopened transport produced metrics")
	}
	c, err := d.wsDial(context.Background(), "tcp", listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	peer, err := listener.Accept()
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	for _, pair := range []struct {
		from, to net.Conn
		size     int
	}{{c, peer, 257}, {peer, c, 8193}} {
		_ = pair.from.SetDeadline(time.Now().Add(time.Second))
		_ = pair.to.SetDeadline(time.Now().Add(time.Second))
		if n, err := pair.from.Write(make([]byte, pair.size)); err != nil || n != pair.size {
			t.Fatal(n, err)
		}
		if _, err := io.ReadFull(pair.to, make([]byte, pair.size)); err != nil {
			t.Fatal(err)
		}
	}
	d.observe(&status)
	if *status.TX != "257" || *status.RX != "8193" || status.Path != "relay" {
		t.Fatal("socket totals are inexact")
	}
	c.Close()
	status = bridge.Status{}
	d.observe(&status)
	if status.Path != "offline" || *status.Peers != 0 || status.RTT != nil || *status.LastError != "engine_unavailable" {
		t.Fatal("closed transport retained live metrics")
	}
	d.websocket.traffic.rx.Store(^uint64(0))
	d.observe(&status)
	if *status.RX != strconv.FormatUint(^uint64(0), 10) {
		t.Fatal("counter lost precision")
	}
	d.websocket.traffic.add(&d.websocket.traffic.rx, 1)
	status = bridge.Status{}
	d.observe(&status)
	if status.RX != nil || status.TX != nil {
		t.Fatal("counter wrapped to a false zero")
	}
}

func TestNodeRTTRejectsStaleOrInvalidEvidence(t *testing.T) {
	for _, info := range []*unix.TCPInfo{nil, {}, {State: 1}, {State: 1, Rtt: 60000001},
		{State: 1, Rtt: 50, Last_ack_recv: 5001}, {State: 8, Rtt: 1000}} {
		if nodeRTT(info) != nil {
			t.Fatal("invalid RTT presented as current")
		}
	}
	if got := nodeRTT(&unix.TCPInfo{State: 1, Rtt: 1501}); got == nil || *got != 2 {
		t.Fatal("expected conservative conversion to milliseconds")
	}
}
