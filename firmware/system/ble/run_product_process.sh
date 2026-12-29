#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
# Linux only. Set up an ephemeral root and mount only runtime dependencies.
# Usage: bash run_product_process.sh <product binary> <cargo --lib test binary>
set -euo pipefail
if [[ $# != 2 || $EUID != 0 ]]; then
    echo 'Requires isolated Linux setup privileges and two compiled BLE binaries' >&2
    exit 2
fi
for binary in "$1" "$2"; do
    [[ -f "$binary" && -x "$binary" ]]
done
fixture=$(realpath "$(dirname "$0")/fixtures/product_process.py")
# Open the three inputs before shadowing /run. No path from the caller is
# interpreted by a child shell, and the worker never executes as root.
exec 3<"$1" 4<"$2" 5<"$fixture"
exec env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C timeout -k 3 60 \
    unshare --mount --propagation private --net --ipc --pid --fork --mount-proc \
    /bin/bash -seu <<'ISOLATED'
umask 077
test "$$" = 1
mount -t tmpfs -o size=256m,nosuid,nodev,mode=0755 ble-process /run
cd /run
install -d -m 0755 usr etc proc dev sys run run/rustsimhub
install -d -m 1777 tmp
install -d -m 0755 -o 1002 -g 1002 run/dbus
install -d -m 2750 -o 1001 -g 1002 run/rustsimhub/recovery
mount --bind /usr usr
mount -o remount,bind,ro,nodev,nosuid usr
for dir in bin sbin lib lib64; do
    if test -d "usr/$dir"; then ln -s "usr/$dir" "$dir"; fi
done
mount -t proc -o nosuid,nodev,noexec proc proc
for device in null urandom; do
    touch "dev/$device"
    mount --bind "/dev/$device" "dev/$device"
done
cat <&3 >worker
cat <&4 >test-ble
cat <&5 >fixture.py
exec 3<&- 4<&- 5<&-
chmod 0755 worker test-ble
printf '%s\n' 'root:x:0:0:root:/:/bin/false' \
    'rustsimhub-core:x:1001:1001::/:/bin/false' \
    'rustsimhub-ble:x:1002:1002::/:/bin/false' >etc/passwd
printf '%s\n' 'root:x:0:' 'rustsimhub-core:x:1001:' 'rustsimhub-ble:x:1002:' >etc/group
printf '%s\n' '0123456789abcdef0123456789abcdef' >etc/machine-id
touch .isolated-ble-process
chmod 0644 etc/passwd etc/group etc/machine-id .isolated-ble-process fixture.py
ulimit -c 0
ulimit -n 128
exec chroot . /usr/bin/python3 -IB /fixture.py </dev/null
ISOLATED
