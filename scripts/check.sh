#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

step() {
  printf '\n== %s ==\n' "$1"
}

step "cargo check --workspace"
cargo check --workspace

step "Rust tests (core/store)"
cargo test -p lineagefs-core -p lineagefs-store --lib

step "Rust tests (daemon)"
cargo test -p lineagefs-daemon --lib --tests

step "Rust tests (gpu)"
cargo test -p lineagefs-gpu --lib

step "Rust tests (bridge)"
cargo test -p lineagefs-bridge --test bridge_ws

step "Version-stack accuracy gate"
cargo run -q -p bench-corpus -- accuracy --json

step "Web build (tsc + vite)"
(
  cd packages/lighttable-web
  npm run build
)

if [ "${LINEAGEFS_SKIP_E2E:-0}" = "1" ]; then
  step "E2E skipped (LINEAGEFS_SKIP_E2E=1)"
else
  BASE_URL="${LINEAGEFS_URL:-http://127.0.0.1:47820}"
  if curl -fsS "${BASE_URL%/}/api/health" >/dev/null 2>&1; then
    step "E2E against ${BASE_URL}"
    (
      cd packages/lighttable-web
      LINEAGEFS_URL="$BASE_URL" npm run e2e
    )
  else
    step "E2E skipped (no daemon at ${BASE_URL})"
  fi
fi

step "All checks passed"
