#!/bin/sh
flags="--verbose --color=never"
# shellcheck disable=SC2086 # the flags are meant to split into words
exec tool $flags "$@"
