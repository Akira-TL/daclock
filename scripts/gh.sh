#!/usr/bin/env bash
set -euo pipefail

token="$(gh auth token -u Akira-TL)"
GH_TOKEN="$token" exec gh "$@"
