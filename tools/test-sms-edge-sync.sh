#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Real Edge HTTPS and Core IPC. Only synthetic fixtures and isolated loopback.
set -euo pipefail
cd "$(dirname "$0")/.."
binary() {
    python3 -c '
import json,sys
paths = [m["executable"] for m in map(json.loads,sys.stdin)
         if m.get("executable") and m["target"]["kind"] == ["bin"]]
assert len(paths)==1
print(paths[0])'
}
edge=$(cargo build --locked --offline -p rustsimhub-edge --message-format=json-render-diagnostics | binary)
core=$(cargo test --locked --offline -p rustsimhub-core --bin rustsimhub-core --no-run --message-format=json-render-diagnostics | binary)
timeout 90s bwrap --unshare-all --die-with-parent --clearenv --setenv PATH /usr/bin \
    --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --ro-bind "$edge" /sms-edge --ro-bind "$core" /sms-core \
    --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run --tmpfs /var \
    --perms 0700 --dir /run/rustsimhub-led-input \
    --perms 0700 --dir /var/lib/rustsimhub-core/state \
    --perms 0700 --dir /tmp/sms --chdir /tmp/sms /usr/bin/bash -ec '
    for phase in first reopen; do
        SMS_SIM_PHASE=$phase /sms-core --ignored --exact authenticated::tests::a3_sms_views::sms_sim::edge_sync
        test -f "$phase.ok"
    done'
