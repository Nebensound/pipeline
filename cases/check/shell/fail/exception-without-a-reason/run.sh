#!/bin/sh
flags="--verbose --color=never"
# shellcheck disable=SC2086
exec tool $flags "$@"
