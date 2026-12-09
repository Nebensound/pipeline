#!/usr/bin/env bash
set -euo pipefail

if [[ $# -eq 0 ]]; then
  echo "usage: release.bash <version>" >&2
  exit 1
fi
case "$1" in
v*) echo "release $1" ;;
*) echo "release v$1" ;;
esac
