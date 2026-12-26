#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# A/B maintenance only. Install dependencies before tmpfiles or enabling the bind.
set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
test "$#" = 1
case "$1" in --apply|--check) ;; *) exit 2 ;; esac
test "$(id -u)" = 0
cd "$(dirname "$0")"
# Fixed reviewed inputs, even when the maintainer runs from a staging directory.
sha256sum --status -c - <<'SUMS'
e687ec7075d38bd7fb78c5efa21495c4e6d7def17b525e4bbb4c1b1a69bb723f  ab-storage-order.conf
fd1bf474d1fe2ad9884ef2e989f50364f9334f2c04b69ed17ec77b4ff4404bc1  web-spool-order.conf
b6e49fd8ed71be4278e4531ddd231a7f0f3b9033693de553ec76fdf2c6d42717  web-spool.mount.in
SUMS
units=/etc/systemd/system
manager_dir="$(dirname "$units")/system.conf.d"
manager="$manager_dir/85-rustsimhub-headless.conf"
# Keep the standalone maintenance kit self-contained. Tests compare these
# exact bytes to the rootfs overlay embedded in the signed patch.
manager_config() { printf '[Manager]\nShowStatus=no\n'; }
app=/var/lib/rustsimhub/rustsimhub-v1/system/app
target=/opt/rustsimhub/web-update
storage=rustsimhub-ab-storage.service
bind='opt-rustsimhub-web\x2dupdate.mount'
early="$units/$storage.d/91-early.conf"
order="$units/$bind.d/91-early.conf"
unit="$units/$bind"

present() { test -e "$1" || test -L "$1"; }
trusted_dir() {
    test "$(realpath -e "$1")" = "$1"
    test -d "$1"
    case "$(stat -c %u:%g:%a "$1")" in 0:0:755|0:0:700) ;; *) exit 1 ;; esac
}
trusted_file() {
    test ! -L "$1"
    test -f "$1"
    test "$(stat -c %u:%g:%a:%h "$1")" = 0:0:644:1
}
check_inputs() {
    trusted_dir "$units"
    trusted_dir "$(dirname "$units")"
    if present "$manager_dir"; then trusted_dir "$manager_dir"; fi
    if present "$manager"; then
        trusted_file "$manager"
        manager_config | cmp - "$manager"
    fi
    trusted_dir /opt/rustsimhub
    trusted_dir "$app"
    trusted_dir "$app/versions"
    trusted_dir /opt/rustsimhub/versions
    test -f /usr/share/rustsimhub/ab-system.json
    test "$(findmnt -nr -M "$app" -o LABEL)" = RSH_APPS
    test "$(findmnt -nr -M "$app" -o FSTYPE)" = ext4
    test "$(findmnt -nr -M "$app" -o SOURCE)" = "$(readlink -e /dev/disk/by-partlabel/RSH_APPS)"
    test "$(stat -c %d:%i "$app/versions")" = "$(stat -c %d:%i /opt/rustsimhub/versions)"
    systemctl is-active --quiet "$storage"
    trusted_file "$units/$storage"
    for dir in "$units/$storage.d" "$units/$bind.d"; do
        if present "$dir"; then trusted_dir "$dir"; fi
    done
    for src in ab-storage-order.conf web-spool-order.conf web-spool.mount.in; do
        test ! -L "$src"
        test -f "$src"
    done
}
same_if_present() {
    if present "$2"; then
        trusted_file "$2"
        cmp "$1" "$2"
    fi
}
verify() {
    systemd-analyze verify --man=no "$units/$storage" "$unit" "$units/rustsimhub-firstboot.service"
    test "$(systemctl show "$storage" -p DefaultDependencies --value)" = no
    systemctl show "$storage" -p Before --value | tr ' ' '\n' | grep -Fxq local-fs.target
    for key in After Requires; do
        systemctl show "$bind" -p "$key" --value | tr ' ' '\n' | grep -Fxq "$storage"
    done
}
# Never hide a previous upload, cross a symlink or take over another mount.
check_spool() {
    if mountpoint -q "$app/web-upload-spool"; then exit 1; fi
    if mountpoint -q "$target"; then
        trusted_dir "$target"
        trusted_dir "$app/web-upload-spool"
        test "$(stat -c %d:%i "$target")" = "$(stat -c %d:%i "$app/web-upload-spool")"
        for part in "$target/inbox" "$target/backup"; do
            test ! -L "$part"
            test -d "$part"
            if mountpoint -q "$part"; then exit 1; fi
        done
        return
    fi
    for dir in "$target" "$app/web-upload-spool"; do
        if present "$dir"; then
            trusted_dir "$dir"
            extra=$(find "$dir" -mindepth 1 -maxdepth 1 ! -name inbox ! -name backup -print -quit)
            test -z "$extra"
            for part in "$dir/inbox" "$dir/backup"; do
                if present "$part"; then
                    test ! -L "$part"
                    test -d "$part"
                    if mountpoint -q "$part"; then exit 1; fi
                    expected=0:0:700
                    if test "$part" = "$dir/inbox"; then expected=986:986:700; fi
                    test "$(stat -c %u:%g:%a "$part")" = "$expected"
                    extra=$(find "$part" -mindepth 1 -print -quit)
                    test -z "$extra"
                fi
            done
        fi
    done
}
check_inputs
if test "$1" = --check; then
    trusted_file "$manager"
    test "$(systemctl show -p ShowStatus --value)" = no
    trusted_file "$unit"
    trusted_file "$order"
    trusted_file "$early"
    cmp web-spool.mount.in "$unit"
    cmp web-spool-order.conf "$order"
    # An existing board-specific preflight may add stricter service checks.
    sed '/^\[Service\]/,$d; /^$/d' "$early" | cmp - ab-storage-order.conf
    verify
    mountpoint -q "$target"
    check_spool
    systemctl is-enabled --quiet "$bind"
    systemctl is-active --quiet "$bind"
    test "$(stat -c %u:%g:%a "$target/inbox")" = 986:986:700
    test "$(stat -c %u:%g:%a "$target/backup")" = 0:0:700
    exit 0
fi
for name in rustsimhub-web-update.service rustsimhub-web-update.timer; do
    test "$(systemctl show "$name" -p ActiveState --value)" = inactive
done
exec 9<"$units"
flock -n 9
check_spool
same_if_present ab-storage-order.conf "$early"
same_if_present web-spool-order.conf "$order"
same_if_present web-spool.mount.in "$unit"
stage=$(mktemp -d "$units/.web-order.XXXXXXXX")
set_status() {
    busctl call org.freedesktop.systemd1 /org/freedesktop/systemd1 \
        org.freedesktop.systemd1.Manager SetShowStatus s "$1"
}
status_changed=no
finish() {
    rc=$?
    trap - EXIT
    for dest in "$unit" "$order" "$early" "$manager"; do
        tmp="$stage/$(basename "$(dirname "$dest")")"
        if test -f "$tmp"; then
            if test "$rc" != 0 && test "$tmp" -ef "$dest"; then unlink "$dest"; fi
            unlink "$tmp"
        fi
    done
    if test -f "$stage/template"; then unlink "$stage/template"; fi
    rmdir "$stage"
    if test "$rc" != 0; then
        systemctl daemon-reload
        if test "$status_changed" = yes; then set_status ""; fi
    fi
    exit "$rc"
}
trap finish EXIT
trap 'exit 1' INT TERM HUP
publish() {
    if present "$2"; then same_if_present "$1" "$2"; return; fi
    parent=$(dirname "$2")
    if ! present "$parent"; then mkdir -m 0755 "$parent"; fi
    trusted_dir "$parent"
    tmp="$stage/$(basename "$parent")"
    install -m 0644 -o 0 -g 0 "$1" "$tmp"
    ln -T "$tmp" "$2"
}
# Do not cover files on the root filesystem or modify an existing live bind.
if ! mountpoint -q "$target"; then
    src="$app/web-upload-spool"
    if ! present "$src"; then mkdir -m 0755 "$src"; fi
    if ! present "$target"; then mkdir -m 0755 "$target"; fi
    if ! present "$src/inbox"; then install -d -m 0700 -o 986 -g 986 "$src/inbox"; fi
    if ! present "$src/backup"; then mkdir -m 0700 "$src/backup"; fi
    check_spool
fi
manager_config >"$stage/template"
publish "$stage/template" "$manager"
publish ab-storage-order.conf "$early"
publish web-spool-order.conf "$order"
publish web-spool.mount.in "$unit"
systemctl daemon-reload
verify
sync -f "$units"
# Apply to the first shutdown too, without restarting PID 1 or the serial login.
status=$(systemctl show -p ShowStatus --value)
if test "$status" != no; then
    test "$status" = yes
    set_status no
    status_changed=yes
    test "$(systemctl show -p ShowStatus --value)" = no
fi
