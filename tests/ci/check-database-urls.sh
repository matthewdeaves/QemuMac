#!/usr/bin/env bash
#
# Check that every URL in the software database is still there.
#
# Fails only on a definite "gone" (404 or 410). These are third-party archives
# (archive.org intermittently answers 500), so a timeout or any other answer is
# a warning. The shape of the database is checked by the unit suite, which does
# not touch the network.
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1

gone=0
while IFS= read -r url; do
    [ -z "$url" ] && continue
    code=$(curl --head --silent --location --max-time 20 --retry 2 \
        --output /dev/null --write-out '%{http_code}' "$url") || true
    case "$code" in
        2??) echo "ok    $url" ;;
        404|410) echo "::error::gone (${code}): $url"; gone=$((gone + 1)) ;;
        *) echo "::warning::unreachable (${code:-no answer}): $url" ;;
    esac
done < <(jq -r '(.cds, .roms) | .[] | .url // empty' iso/software-database.json)

[ "$gone" -eq 0 ] || { echo "${gone} database URL(s) no longer exist"; exit 1; }
