#!/usr/bin/env bash
# Build ScriptDock.app (release). Can be run from any folder.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

fail() { echo "error: $*" >&2; exit 1; }

# rustup installs here, but a shell opened before that doesn't have it in PATH
export PATH="$PATH:$HOME/.cargo/bin"

[[ "$(uname)" == "Darwin" ]] || fail "ScriptDock can only be built on macOS"
xcode-select -p >/dev/null 2>&1 || fail "Xcode Command Line Tools not found, run: xcode-select --install"
command -v cargo >/dev/null || fail "Rust not found, install it from https://rustup.rs"
command -v npm >/dev/null || fail "npm not found, install Node.js from https://nodejs.org"

echo "==> Installing dependencies"
npm ci

echo "==> Building"
npm run build

app="${CARGO_TARGET_DIR:-$PWD/src-tauri/target}/release/bundle/macos/ScriptDock.app"
[[ -d "$app" ]] || fail "build finished, but $app was not found"
echo "==> Done: $app"
