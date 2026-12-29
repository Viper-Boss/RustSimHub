#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Current checkout only: production HTTPS/router and Go adapter, synthetic modem.
set -euo pipefail
cd "$(dirname "$0")/.."
binary() {
    cargo test --locked --offline -p "$1" --bin "$1" --no-run --message-format=json-render-diagnostics |
        python3 -c '
import json,sys
paths = [m["executable"] for m in map(json.loads,sys.stdin)
         if m.get("executable") and m["target"]["kind"] == ["bin"]]
if len(paths)!=1: raise SystemExit("expected one Linux test executable")
print(paths[0])'
}
core=$(binary rustsimhub-core)
edge=$(binary rustsimhub-edge)
export GOPROXY=off GOSUMDB=off GOWORK=off GOTOOLCHAIN=local GOENV=off
umask 077
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
go -C tools/nas-adapter test -c -o "$tmp/go-control" ./control
unshare --user --map-current-user --net --keep-caps bash -ec '
    ip link set lo up
    exec setpriv --no-new-privs --inh-caps=-all --ambient-caps=-all --bounding-set=-all env -i PATH=/usr/bin:/bin RSH_A3_NAS=1 python3 -IB - "$@"
' sim "$core" "$edge" "$tmp/go-control" <<'PY'
import json, os, socket, sys, tempfile, time
from pathlib import Path
from subprocess import Popen, run

if [n for _,n in socket.if_nameindex()] != ["lo"] or os.geteuid()==0:
    raise SystemExit("requires an unprivileged loopback-only namespace")

with tempfile.TemporaryDirectory(prefix="nas-") as directory:
    root=Path(directory)
    os.environ["RSH_A3_NAS_CORE"]=directory
    children=[]
    def start(binary, case, ready):
        child=Popen([binary,"--ignored","--exact",case])
        children.append(child)
        deadline=time.monotonic()+15
        while not (root/ready).exists():
            if child.poll() is not None or time.monotonic()>=deadline:
                raise RuntimeError("fixture failed to start: "+case)
            time.sleep(.02)
    try:
        start(sys.argv[1],"calls::checks::nas_a3::original_core_nas_fixture","core-request-count")
        start(sys.argv[2],"linux::tests::a3_nas::original_edge_fixture","edge.json")
        name="TestA3ActualEdgeCoreAuthControlRevocationAndOriginalOperation"
        r=run([sys.argv[3],"-test.v","-test.timeout=45s","-test.run=^"+name+"$"],
              check=True, timeout=50, stdout=-1, text=True)
        if "--- PASS: "+name not in r.stdout or any(c.wait(timeout=12) for c in children):
            raise RuntimeError("adapter test skipped or fixture failed")
        result=json.loads((root/"core-result.json").read_text())
        if [result[k] for k in ("creates","starts","tones","hangups","physical_modem")] != [1,1,0,1,False]:
            raise RuntimeError("unexpected simulated operation count")
        print("PASS Go adapter / HTTPS Edge / Core, one start and one cleanup")
    finally:
        for child in children:
            if child.poll() is None:
                child.kill()
            child.wait()
PY
