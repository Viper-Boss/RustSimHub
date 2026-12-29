//go:build nkn_sdk_candidate

// SPDX-License-Identifier: AGPL-3.0-only
package managed

import (
	"net"
	"strconv"

	"github.com/Viper-Boss/RustSimHub/tools/nkn-engine/bridge"
	"golang.org/x/sys/unix"
)

// This is the kernel's smoothed RTT to the current NKN node, in microseconds.
// It is neither a probe nor end-to-end latency to a remote device.
func tcpInfo(conn net.Conn) *unix.TCPInfo {
	tcp, ok := conn.(*net.TCPConn)
	if !ok {
		return nil
	}
	raw, err := tcp.SyscallConn()
	if err != nil {
		return nil
	}
	var info *unix.TCPInfo
	if raw.Control(func(fd uintptr) {
		info, err = unix.GetsockoptTCPInfo(int(fd), unix.IPPROTO_TCP, unix.TCP_INFO)
	}) != nil || err != nil {
		return nil
	}
	return info
}

func nodeRTT(info *unix.TCPInfo) *uint32 {
	if info == nil || info.State != unix.BPF_TCP_ESTABLISHED || info.Rtt == 0 ||
		info.Rtt > 60000000 || info.Last_ack_recv > 5000 {
		return nil
	}
	ms := (info.Rtt + 999) / 1000
	return &ms
}

// Observe only the one SDK-registered node socket. No peer identifiers,
// addresses, packet contents or OS errors cross the status boundary.
func (d *scopedDialer) observe(status *bridge.Status) {
	d.mu.Lock()
	ws := d.websocket
	d.mu.Unlock()
	if ws == nil || ws.traffic == nil {
		return
	}
	info := tcpInfo(ws.Conn)
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.websocket != ws {
		return
	}
	rx := strconv.FormatUint(ws.traffic.rx.Load(), 10)
	tx := strconv.FormatUint(ws.traffic.tx.Load(), 10)
	if !ws.traffic.overflow.Load() {
		status.RX, status.TX = &rx, &tx
	}
	_, active := d.connections[ws]
	if d.closed || !active || status.LastError != nil || info != nil && info.State != unix.BPF_TCP_ESTABLISHED {
		status.Path = "offline"
		status.Peers = new(uint32)
		if status.LastError == nil {
			code := "engine_unavailable"
			status.LastError = &code
		}
		return
	}
	if info == nil {
		return
	}
	// This implementation registers a single relay node, never a direct
	// peer or independent DHT. Neither public reachability nor users follow.
	nodes := uint32(1)
	status.Path, status.Peers, status.RTT = "relay", &nodes, nodeRTT(info)
}
