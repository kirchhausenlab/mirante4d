#!/usr/bin/env bash
set -euo pipefail

BIN="${1:?usage: verify-abi.sh <binary> [max-glibc]}"
MAX_ALLOWED="${2:-2.28}"

if [[ ! -f "$BIN" ]]; then
  echo "error: binary not found: $BIN" >&2
  exit 1
fi

MAX_FOUND="$(readelf --version-info "$BIN" \
  | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' \
  | sed 's/^GLIBC_//' \
  | sort -Vu \
  | tail -n1 || true)"

if [[ -z "$MAX_FOUND" ]]; then
  echo "error: failed to read GLIBC version info from $BIN" >&2
  exit 1
fi

echo "Highest GLIBC symbol required: GLIBC_${MAX_FOUND} (limit: GLIBC_${MAX_ALLOWED})"
HIGHER="$(printf '%s\n%s\n' "$MAX_FOUND" "$MAX_ALLOWED" | sort -V | tail -n1)"
if [[ "$HIGHER" != "$MAX_ALLOWED" ]]; then
  echo "error: binary requires GLIBC_${MAX_FOUND}, exceeding limit GLIBC_${MAX_ALLOWED}" >&2
  exit 1
fi

ALLOWED_LIBS_REGEX='^(linux-vdso\.so\.1|libc\.so\.6|libm\.so\.6|libgcc_s\.so\.1|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|ld-linux-x86-64\.so\.2)$'
LDD_OUT="$(ldd "$BIN")"
echo "$LDD_OUT"

BAD_LIBS=()
while IFS= read -r line; do
  lib="$(echo "$line" | awk '{print $1}')"
  lib="$(basename "$lib")"
  if [[ -n "$lib" && ! "$lib" =~ $ALLOWED_LIBS_REGEX ]]; then
    BAD_LIBS+=("$lib")
  fi
done <<< "$LDD_OUT"

if [[ ${#BAD_LIBS[@]} -gt 0 ]]; then
  echo "error: unexpected dynamic library dependencies: ${BAD_LIBS[*]}" >&2
  exit 1
fi

echo "ABI check passed: $BIN (GLIBC <= ${MAX_ALLOWED}, base C runtime only)"
