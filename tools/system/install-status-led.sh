#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Rollback-capable supplemental installer for rustsimhub-status-led on UFI003/UFI001C.
# Preserves explicit `off` in /etc/rustsimhub/status-led.conf and refuses unknown boards.
set -eu
LC_ALL=C
export LC_ALL

usage() {
  echo "Usage:" >&2
  echo "  $0 --binary <path> --sha256 <64-hex> [--unit <path>] --backup-dir <dir> [--root <dir>] [--no-systemctl] [--skip-elf-check]" >&2
  echo "  $0 --rollback <backup-dir> [--root <dir>] [--no-systemctl]" >&2
  exit 2
}

mode=""
binary=""
expected_sha=""
unit_src=""
backup_dir=""
root=""
use_systemctl=yes
check_elf=yes

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) mode=install; binary=${2:-}; shift 2 ;;
    --sha256) expected_sha=${2:-}; shift 2 ;;
    --unit) unit_src=${2:-}; shift 2 ;;
    --backup-dir) backup_dir=${2:-}; shift 2 ;;
    --rollback) mode=rollback; backup_dir=${2:-}; shift 2 ;;
    --root) root=${2:-}; shift 2 ;;
    --no-systemctl) use_systemctl=no; shift ;;
    --skip-elf-check) check_elf=no; shift ;;
    *) usage ;;
  esac
done

[ -n "$mode" ] && [ -n "$backup_dir" ] || usage

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

size_of() {
  wc -c < "$1" | tr -d '[:space:]'
}

manifest_get_unique() {
  key=$1
  file=$2
  matches=$(awk -F= -v k="$key" '$1 == k { count++; val = substr($0, length(k) + 2) } END { if (count == 1) print val; else exit 1 }' "$file") || return 1
  printf '%s' "$matches"
}

check_board() {
  compat="$root/sys/firmware/devicetree/base/compatible"
  [ -r "$compat" ] || { echo "status-led install: missing $compat" >&2; exit 1; }
  has_003=no
  has_001c=no
  if tr '\000' '\n' < "$compat" | grep -Fxq 'thwc,ufi003'; then has_003=yes; fi
  if tr '\000' '\n' < "$compat" | grep -Fxq 'thwc,ufi001c'; then has_001c=yes; fi
  if [ "$has_003" = yes ] && [ "$has_001c" = yes ]; then
    echo "status-led install: ambiguous board compatible matches both ufi003 and ufi001c" >&2
    exit 1
  elif [ "$has_003" = yes ]; then
    echo "thwc,ufi003"
  elif [ "$has_001c" = yes ]; then
    echo "thwc,ufi001c"
  else
    echo "status-led install: unsupported board compatible" >&2
    exit 1
  fi
}

bin_dst="$root/usr/libexec/rustsimhub/rustsimhub-status-led"
unit_dst="$root/etc/systemd/system/rustsimhub-status-led.service"
wants_dst="$root/etc/systemd/system/multi-user.target.wants/rustsimhub-status-led.service"
conf_dst="$root/etc/rustsimhub/status-led.conf"

if [ "$mode" = rollback ]; then
  [ -d "$backup_dir" ] && [ -f "$backup_dir/manifest" ] && [ ! -L "$backup_dir/manifest" ] || { echo "status-led rollback: invalid backup dir" >&2; exit 1; }
  manifest="$backup_dir/manifest"
  # Validate manifest syntax, uniqueness of every key, and exact required entries before touching any file.
  awk -F= '
    /^[a-z0-9_]+=[A-Za-z0-9_]+$/ {
      if (seen[$1]++) exit 1
      next
    }
    { exit 1 }
  ' "$manifest" || { echo "status-led rollback: malformed or duplicate entries in manifest" >&2; exit 1; }

  bin_state=$(manifest_get_unique binary "$manifest") || { echo "status-led rollback: missing binary entry" >&2; exit 1; }
  unit_state=$(manifest_get_unique unit "$manifest") || { echo "status-led rollback: missing unit entry" >&2; exit 1; }
  wants_state=$(manifest_get_unique wants "$manifest") || { echo "status-led rollback: missing wants entry" >&2; exit 1; }
  conf_state=$(manifest_get_unique conf "$manifest") || { echo "status-led rollback: missing conf entry" >&2; exit 1; }

  for st in "$bin_state" "$unit_state" "$wants_state" "$conf_state"; do
    case "$st" in present|absent) ;; *) echo "status-led rollback: invalid manifest state $st" >&2; exit 1 ;; esac
  done

  verify_backup_file() {
    key=$1
    fname=$2
    min_size=$3
    bpath="$backup_dir/$fname"
    if [ "$4" = absent ]; then
      if [ -e "$bpath" ] || [ -L "$bpath" ] || grep -Eq "^${key}_(size|sha256)=" "$manifest"; then
        echo "status-led rollback: conflicting absent entry for $fname" >&2
        exit 1
      fi
      return 0
    fi
    [ -f "$bpath" ] && [ ! -L "$bpath" ] || { echo "status-led rollback: missing backup $fname" >&2; exit 1; }
    exp_size=$(manifest_get_unique "${key}_size" "$manifest") || { echo "status-led rollback: missing ${key}_size" >&2; exit 1; }
    exp_sha=$(manifest_get_unique "${key}_sha256" "$manifest") || { echo "status-led rollback: missing ${key}_sha256" >&2; exit 1; }
    printf '%s\n' "$exp_size" | grep -Eq '^[0-9]+$' || { echo "status-led rollback: invalid ${key}_size" >&2; exit 1; }
    printf '%s\n' "$exp_sha" | grep -Eq '^[a-f0-9]{64}$' || { echo "status-led rollback: invalid ${key}_sha256" >&2; exit 1; }
    [ "$exp_size" -ge "$min_size" ] || { echo "status-led rollback: ${key}_size below minimum" >&2; exit 1; }
    act_size=$(size_of "$bpath")
    act_sha=$(sha256_of "$bpath")
    [ "$act_size" = "$exp_size" ] && [ "$act_sha" = "$exp_sha" ] || { echo "status-led rollback: backup $fname integrity mismatch" >&2; exit 1; }
  }

  verify_backup_file binary rustsimhub-status-led 1 "$bin_state"
  verify_backup_file unit rustsimhub-status-led.service 1 "$unit_state"
  verify_backup_file conf status-led.conf 1 "$conf_state"

  if [ "$bin_state" = present ]; then
    mkdir -p "$(dirname "$bin_dst")"
    cp -p "$backup_dir/rustsimhub-status-led" "$bin_dst.rollback"
    chmod 0555 "$bin_dst.rollback"
    mv -f "$bin_dst.rollback" "$bin_dst"
    [ "$(sha256_of "$bin_dst")" = "$(manifest_get_unique binary_sha256 "$manifest")" ] || { echo "status-led rollback: restored binary verification failed" >&2; exit 1; }
  else
    rm -f "$bin_dst"
  fi
  if [ "$unit_state" = present ]; then
    mkdir -p "$(dirname "$unit_dst")"
    cp -p "$backup_dir/rustsimhub-status-led.service" "$unit_dst.rollback"
    chmod 0644 "$unit_dst.rollback"
    mv -f "$unit_dst.rollback" "$unit_dst"
    [ "$(sha256_of "$unit_dst")" = "$(manifest_get_unique unit_sha256 "$manifest")" ] || { echo "status-led rollback: restored unit verification failed" >&2; exit 1; }
  else
    rm -f "$unit_dst"
  fi
  if [ "$wants_state" = present ]; then
    mkdir -p "$(dirname "$wants_dst")"
    ln -snf '../rustsimhub-status-led.service' "$wants_dst"
  else
    rm -f "$wants_dst"
  fi
  if [ "$conf_state" = present ]; then
    mkdir -p "$(dirname "$conf_dst")"
    cp -p "$backup_dir/status-led.conf" "$conf_dst.rollback"
    chmod 0644 "$conf_dst.rollback"
    mv -f "$conf_dst.rollback" "$conf_dst"
    [ "$(sha256_of "$conf_dst")" = "$(manifest_get_unique conf_sha256 "$manifest")" ] || { echo "status-led rollback: restored conf verification failed" >&2; exit 1; }
  else
    rm -f "$conf_dst"
  fi
  if [ "$use_systemctl" = yes ]; then
    systemctl daemon-reload
    if [ -e "$wants_dst" ] && [ -x "$bin_dst" ]; then
      systemctl restart rustsimhub-status-led.service
    else
      systemctl stop rustsimhub-status-led.service 2>/dev/null || true
    fi
  fi
  echo "status-led rollback: restored from $backup_dir"
  exit 0
fi

[ -n "$binary" ] && [ -n "$expected_sha" ] || usage
printf '%s\n' "$expected_sha" | grep -Eq '^[a-f0-9]{64}$' || { echo "status-led install: invalid sha256 format" >&2; exit 1; }
[ -f "$binary" ] && [ ! -L "$binary" ] || { echo "status-led install: missing regular binary $binary" >&2; exit 1; }
actual_sha=$(sha256_of "$binary")
[ "$actual_sha" = "$expected_sha" ] || { echo "status-led install: sha256 mismatch (expected $expected_sha, got $actual_sha)" >&2; exit 1; }
if [ "$check_elf" = yes ] && command -v readelf >/dev/null 2>&1; then
  readelf -h "$binary" | grep -q 'AArch64' || { echo "status-led install: binary is not AArch64 ELF" >&2; exit 1; }
fi
if [ -n "$unit_src" ]; then
  [ -f "$unit_src" ] && [ ! -L "$unit_src" ] || { echo "status-led install: missing regular unit $unit_src" >&2; exit 1; }
else
  [ -f "$unit_dst" ] && [ ! -L "$unit_dst" ] || { echo "status-led install: missing unit file (provide --unit or install unit first)" >&2; exit 1; }
fi
board=$(check_board)

# Validate existing configuration BEFORE touching any destination or backup.
conf_mode="auto"
conf_exists=no
if [ -e "$conf_dst" ] || [ -L "$conf_dst" ]; then
  [ -f "$conf_dst" ] && [ ! -L "$conf_dst" ] || { echo "status-led install: invalid status-led.conf file type" >&2; exit 1; }
  conf_exists=yes
  conf_mode=$(cat "$conf_dst")
  case "$conf_mode" in
    auto|off) ;;
    *) echo "status-led install: invalid existing status-led.conf mode" >&2; exit 1 ;;
  esac
fi

[ ! -e "$backup_dir" ] || { echo "status-led install: backup dir already exists: $backup_dir" >&2; exit 1; }
mkdir -p "$backup_dir"
chmod 0700 "$backup_dir"
: > "$backup_dir/manifest"
if [ -f "$bin_dst" ]; then
  cp -p "$bin_dst" "$backup_dir/rustsimhub-status-led"
  echo 'binary=present' >> "$backup_dir/manifest"
  echo "binary_size=$(size_of "$backup_dir/rustsimhub-status-led")" >> "$backup_dir/manifest"
  echo "binary_sha256=$(sha256_of "$backup_dir/rustsimhub-status-led")" >> "$backup_dir/manifest"
else
  echo 'binary=absent' >> "$backup_dir/manifest"
fi
if [ -f "$unit_dst" ]; then
  cp -p "$unit_dst" "$backup_dir/rustsimhub-status-led.service"
  echo 'unit=present' >> "$backup_dir/manifest"
  echo "unit_size=$(size_of "$backup_dir/rustsimhub-status-led.service")" >> "$backup_dir/manifest"
  echo "unit_sha256=$(sha256_of "$backup_dir/rustsimhub-status-led.service")" >> "$backup_dir/manifest"
else
  echo 'unit=absent' >> "$backup_dir/manifest"
fi
if [ -L "$wants_dst" ] || [ -e "$wants_dst" ]; then
  echo 'wants=present' >> "$backup_dir/manifest"
else
  echo 'wants=absent' >> "$backup_dir/manifest"
fi
if [ -f "$conf_dst" ]; then
  cp -p "$conf_dst" "$backup_dir/status-led.conf"
  echo 'conf=present' >> "$backup_dir/manifest"
  echo "conf_size=$(size_of "$backup_dir/status-led.conf")" >> "$backup_dir/manifest"
  echo "conf_sha256=$(sha256_of "$backup_dir/status-led.conf")" >> "$backup_dir/manifest"
else
  echo 'conf=absent' >> "$backup_dir/manifest"
fi

mkdir -p "$(dirname "$bin_dst")" "$(dirname "$unit_dst")" "$(dirname "$wants_dst")" "$(dirname "$conf_dst")"
cp "$binary" "$bin_dst.pending"
chmod 0555 "$bin_dst.pending"
mv -f "$bin_dst.pending" "$bin_dst"

if [ -n "$unit_src" ]; then
  cp "$unit_src" "$unit_dst.pending"
  chmod 0644 "$unit_dst.pending"
  mv -f "$unit_dst.pending" "$unit_dst"
fi

if [ "$conf_exists" = no ]; then
  printf 'auto\n' > "$conf_dst.pending"
  chmod 0644 "$conf_dst.pending"
  mv -f "$conf_dst.pending" "$conf_dst"
fi

ln -snf '../rustsimhub-status-led.service' "$wants_dst"

if [ "$use_systemctl" = yes ]; then
  systemctl daemon-reload
  if [ "$conf_mode" = auto ]; then
    systemctl restart rustsimhub-status-led.service
  else
    systemctl stop rustsimhub-status-led.service 2>/dev/null || true
  fi
fi

echo "status-led install: ok board=$board mode=$conf_mode backup=$backup_dir"
