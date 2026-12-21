#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$repo_root/logs"
log_file="$repo_root/logs/build-windows.log"

cargo xwin build --release --manifest-path "$repo_root/Cargo.toml" \
  --target x86_64-pc-windows-msvc -p daclock >"$log_file" 2>&1

printf 'Built Windows release binaries:\n'
printf '  %s/target/x86_64-pc-windows-msvc/release/daclock.exe\n' "$repo_root"
printf '  %s/target/x86_64-pc-windows-msvc/release/daclock-cli.exe\n' "$repo_root"
