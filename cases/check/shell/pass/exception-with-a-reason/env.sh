#!/bin/sh
# shellcheck source=/dev/null # the profile of the machine, not a file of the repository
. /etc/profile
if [ -n "${1:-}" ]; then # shellcheck disable=SC2086 # the argument is meant to split
  echo $1
fi
