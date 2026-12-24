#!/bin/sh
# The one ShellCheck run, for CI and the pre-push hook.
cd "$(dirname "$0")/../.." || exit 1
exec shellcheck -x tests/sandbox.sh tests/ci/*.sh .githooks/pre-push
