#!/bin/sh
if [ -n "${1:-}" ]; then # shellcheck disable=SC2086
  echo $1
fi
