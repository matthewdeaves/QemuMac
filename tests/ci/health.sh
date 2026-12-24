#!/bin/sh
# What CI holds the code to beyond its tests: the lints and limits of
# `cargo health`, which include anything unused, and no copied code.
# jscpd comes from `npm install -g jscpd`.
cd "$(dirname "$0")/../.." || exit 1
cargo health || exit 1
exec jscpd --formats-exts rust:rs --min-lines 8 --min-tokens 50 --threshold 0 \
  --reporters console --no-colors src tests
