#!/bin/sh
set -eu

# shellcheck source=scripts/common.sh
. "$(dirname "$0")/common.sh"

for target in "$@"; do
  say "building $target"
done
