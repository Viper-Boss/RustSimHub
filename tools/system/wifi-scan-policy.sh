#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
# Explicit maintenance of the running slot only. No service/connection changes.
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
umask 077
fail() { echo "wifi-scan-policy: $*" >&2; exit 1; }
mode=${1---check}
[[ $# -le 1 && ($mode == --check || $mode == --apply || $mode == --rollback) ]] || fail 'expected --check, --apply or --rollback'
[[ $EUID == 0 ]] || fail 'maintenance root required'

old=1712437963bf11875e63ffce7aa74c669841e53bd25d4422f4adec87d6875f04
new=99f9baa0eabeccf9f94cda9f5dea90fff83b4db9be1b47fc06bc4db9a5ea8153
root=/
dir=${root}etc/polkit-1/rules.d
rule=$dir/45-rustsimhub.rules
backup=$dir/.rustsimhub-before-wifi-scan
for d in "$root" "${root}etc" "${root}etc/polkit-1" "$dir"; do
    [[ ! -L $d && -d $d && $(stat -c '%u:%a' "$d") =~ ^0:[0-7]?[0-7][0145][0145]$ ]] || fail 'unsafe policy directory'
done
exec 9<"$dir"
flock -n 9 || fail 'policy directory busy'

digest() {
    [[ ! -L $1 && -f $1 && $(stat -c '%u:%g:%h:%a' "$1") == "0:0:1:$2" && $(stat -c %s "$1") -le 4096 ]] || return 1
    sha256sum < "$1" | cut -d' ' -f1
}
before=$(digest "$rule" 644) || fail 'unsafe rule file'
[[ $before == "$new" || $before == "$old" ]] || fail 'unknown policy, refusing to replace'

# Bind pkcheck to the current process instance. Never activate a stopped unit.
subject() {
    local pid=$1 role=$2 uid record start
    local -a fields
    uid=$(id -u "rustsimhub-$role") || return 1
    [[ $uid =~ ^[1-9][0-9]*$ && $(awk '/^Uid:/ {print $2,$3}' "${root}proc/$pid/status") == "$uid $uid" ]] || return 1
    record=$(<"${root}proc/$pid/stat") || return 1
    read -ra fields <<< "${record##*) }"
    start=${fields[19]:-}
    [[ $start =~ ^[0-9]+$ ]] || return 1
    echo "$pid,$start,$uid"
}
probe() {
    local role unit pid instance rc state
    for role in core edge media forwarder; do
        unit=rustsimhub-$role.service
        pid=$(systemctl show -p MainPID --value "$unit") || return 1
        if [[ $pid == 0 && $role != core ]]; then
            state=$(systemctl show -p ActiveState --value "$unit") || return 1
            [[ $state == inactive ]] || return 1
            echo "$role=inactive"
            continue
        fi
        [[ $pid =~ ^[1-9][0-9]*$ ]] || return 1
        instance=$(subject "$pid" "$role") || return 1
        rc=0
        timeout 3 pkcheck --process "$instance" --action-id org.freedesktop.NetworkManager.wifi.scan || rc=$?
        [[ $(systemctl show -p MainPID --value "$unit") == "$pid" && $(subject "$pid" "$role") == "$instance" ]] || return 1
        echo "$role=$rc"
        if [[ $role == core && $1 == "$new" ]]; then
            [[ $rc == 0 ]] || return 1
        else
            [[ $rc == 1 ]] || return 1
        fi
    done
}
verify() {
    local i
    for i in {1..8}; do
        [[ $(digest "$rule" 644) == "$1" ]] || return 1
        if probe "$1" && [[ $(digest "$rule" 644) == "$1" ]]; then return 0; fi
        sleep 0.25
    done
    return 1
}

if [[ $mode == --check ]]; then
    probe "$before" || fail 'rule and live permission disagree or probe failed'
    if [[ $before == "$old" ]]; then echo 'legacy: scan denied'; exit 3; fi
    echo 'current: scan restricted to Core among active project services'
    exit 0
fi

tmp=
restore=0
revert() {
    [[ $(digest "$backup" 600) == "$old" ]] || fail 'no intact local preimage'
    tmp=$(mktemp "$dir/.wifi-scan.XXXXXXXX")
    cat "$backup" > "$tmp"
    chmod 644 "$tmp"
    [[ $(digest "$tmp" 644) == "$old" && $(digest "$rule" 644) == "$new" ]] || fail 'rollback inputs changed'
    sync "$tmp"
    mv -fT -- "$tmp" "$rule"
    tmp=
    sync "$dir"
    verify "$old" || fail 'rollback needs inspection'
    echo 'restored legacy policy'
}
cleanup() {
    trap - EXIT
    if [[ -n $tmp ]]; then rm -f -- "$tmp"; tmp=; fi
    if [[ $restore == 1 && $(digest "$rule" 644) == "$new" ]]; then
        echo 'activation failed, reverting' >&2
        revert
    fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
if [[ $mode == --rollback ]]; then
    if [[ $before == "$old" ]]; then
        # No change is needed, including when an earlier rollback was interrupted.
        # Never consume or overwrite a stale backup while reporting success.
        if [[ -e $backup || -L $backup ]]; then
            [[ $(digest "$backup" 600) == "$old" ]] || fail 'invalid preimage; legacy policy unchanged'
        fi
        probe "$old" || fail 'legacy verification failed'
        exit 0
    fi
    revert
    exit 0
fi
probe "$before" || fail 'preflight failed'
if [[ $before == "$new" ]]; then echo 'already current'; exit 0; fi

# Neither the backup nor the same-directory staging file ends in .rules.
if [[ ! -e $backup && ! -L $backup ]]; then
    tmp=$(mktemp "$dir/.wifi-scan.XXXXXXXX")
    cat "$rule" > "$tmp"
    [[ $(digest "$tmp" 600) == "$old" ]] || fail 'preimage mismatch'
    sync "$tmp"
    mv -nT -- "$tmp" "$backup"
    [[ ! -e $tmp ]] || fail 'preimage changed concurrently'
    tmp=
    sync "$dir"
fi
[[ $(digest "$backup" 600) == "$old" ]] || fail 'unsafe preimage'
tmp=$(mktemp "$dir/.wifi-scan.XXXXXXXX")
sed '/"org\.freedesktop\.NetworkManager\.network-control",$/a\                   "org.freedesktop.NetworkManager.wifi.scan",' "$backup" > "$tmp"
chmod 644 "$tmp"
[[ $(digest "$tmp" 644) == "$new" ]] || fail 'postimage mismatch'
sync "$tmp"
[[ $(digest "$rule" 644) == "$old" ]] || fail 'rule changed concurrently'
restore=1
mv -fT -- "$tmp" "$rule"
tmp=
sync "$dir"
verify "$new" || fail 'scan authorization not effective'
restore=0
echo 'updated and verified'
