#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MODE="portable"

case "${1:-}" in
  ""|"--portable") MODE="portable" ;;
  "--native") MODE="native" ;;
  "-h"|"--help")
    cat <<'EOF'
Usage: build-release.sh [--portable | --native]

  --portable  Build inside quay.io/pypa/manylinux_2_28_x86_64 via Docker (GLIBC <= 2.28, default)
  --native    Build directly on the host machine (uses host glibc version)
EOF
    exit 0
    ;;
  *)
    echo "error: unknown option '$1' (expected --portable or --native)" >&2
    exit 2
    ;;
esac

cd "$ROOT"
mkdir -p "$ROOT/dist"

if [[ "$MODE" == "portable" ]]; then
  if ! command -v docker >/dev/null 2>&1; then
    echo "error: docker is required for --portable (or pass --native for a host build)" >&2
    exit 1
  fi
  IMAGE="quay.io/pypa/manylinux_2_28_x86_64"
  HOST_UID="$(id -u)"
  HOST_GID="$(id -g)"
  docker run --rm \
    -v "$ROOT:/workspace:rw" \
    -v "m4d-manylinux228-cache:/cache:rw" \
    -e "CARGO_HOME=/cache/cargo" \
    -e "RUSTUP_HOME=/cache/rustup" \
    -e "CARGO_TARGET_DIR=/cache/target" \
    -e "HOST_UID=$HOST_UID" \
    -e "HOST_GID=$HOST_GID" \
    "$IMAGE" \
    bash -euo pipefail -c '
      export PATH="/cache/cargo/bin:$PATH"
      if ! command -v cargo >/dev/null 2>&1; then
        curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
          | sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable
      fi
      cd /workspace
      cargo build --release -p m4d-app --bin m4d-app
      BIN="/cache/target/release/m4d-app"
      bash /workspace/packaging/linux/verify-abi.sh "$BIN" 2.28

      OUT_DIR="/workspace/dist/mirante4d-linux-x86_64"
      rm -rf "$OUT_DIR"
      mkdir -p "$OUT_DIR"
      cp "$BIN" "$OUT_DIR/mirante4d"
      cp /workspace/packaging/linux/mirante4d.desktop "$OUT_DIR/"
      cp /workspace/README.md "$OUT_DIR/"
      cp /workspace/LICENSE "$OUT_DIR/"
      cp /workspace/assets/fonts/LICENSE.txt "$OUT_DIR/FONT_LICENSE.txt"
      tar --owner=0 --group=0 -C /workspace/dist -czf /workspace/dist/mirante4d-linux-x86_64.tar.gz mirante4d-linux-x86_64
      (cd /workspace/dist && sha256sum mirante4d-linux-x86_64.tar.gz > mirante4d-linux-x86_64.tar.gz.sha256)
      chown -R "$HOST_UID:$HOST_GID" /workspace/dist
    '
else
  cargo build --release -p m4d-app --bin m4d-app
  BIN="$ROOT/target/release/m4d-app"
  MAX_GLIBC="$(readelf --version-info "$BIN" \
    | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' \
    | sed 's/^GLIBC_//' \
    | sort -Vu \
    | tail -n1)"
  bash "$ROOT/packaging/linux/verify-abi.sh" "$BIN" "$MAX_GLIBC"

  OUT_DIR="$ROOT/dist/mirante4d-linux-x86_64"
  rm -rf "$OUT_DIR"
  mkdir -p "$OUT_DIR"
  cp "$BIN" "$OUT_DIR/mirante4d"
  cp "$ROOT/packaging/linux/mirante4d.desktop" "$OUT_DIR/"
  cp "$ROOT/README.md" "$OUT_DIR/"
  cp "$ROOT/LICENSE" "$OUT_DIR/"
  cp "$ROOT/assets/fonts/LICENSE.txt" "$OUT_DIR/FONT_LICENSE.txt"
  tar -C "$ROOT/dist" -czf "$ROOT/dist/mirante4d-linux-x86_64.tar.gz" mirante4d-linux-x86_64
  (cd "$ROOT/dist" && sha256sum mirante4d-linux-x86_64.tar.gz > mirante4d-linux-x86_64.tar.gz.sha256)
fi

ls -lh "$ROOT/dist/mirante4d-linux-x86_64.tar.gz"
cat "$ROOT/dist/mirante4d-linux-x86_64.tar.gz.sha256"
