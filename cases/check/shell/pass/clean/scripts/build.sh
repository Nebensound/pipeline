#!/bin/sh
set -eu

# shellcheck source=scripts/common.sh # the path is worked out when it runs
. "$(dirname "$0")/common.sh"
# shellcheck source=scripts/loud.sh # the path is worked out when it runs
. "$(dirname "$0")/loud.sh"

for target in "$@"; do
  say "building $target"
  shout "$target"
done
