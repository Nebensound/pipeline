#!/bin/sh
if [ -n "${1:-}" ]; then
  case "$1" in
  -q) exit 0 ;;
  esac
fi
