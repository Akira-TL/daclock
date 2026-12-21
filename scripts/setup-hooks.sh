#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

git -C "$repo_root" config core.hooksPath .githooks
git -C "$repo_root" config user.name "Akira-TL"
git -C "$repo_root" config user.email "Akira.TL.code@outlook.com"

chmod +x "$repo_root/.githooks/pre-commit" "$repo_root/.githooks/pre-push"
printf 'Configured daclock hooks and Git identity: Akira-TL <Akira.TL.code@outlook.com>\n'
