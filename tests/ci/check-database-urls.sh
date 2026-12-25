#!/usr/bin/env bash
#
# Check that every URL in the software database is still there.
#
# Fails only on a definite "gone" (404 or 410, or an FTP server's refusal). These are third-party archives
# (archive.org intermittently answers 500), so a timeout or any other answer is
# a warning. The shape of the database is checked by `cargo test`, which does
# not touch the network.
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1

# Not in a process substitution below, whose failure set -e does not see.
urls=$(jq -r '(.cds, .roms) | .[] | .url // empty' iso/software-database.json)
[ -n "$urls" ] || { echo "::error::no URL in the database"; exit 1; }

gone=0
while IFS= read -r url; do
    [ -z "$url" ] && continue
    code=$(curl --head --silent --location --max-time 20 --retry 2 \
        --output /dev/null --write-out '%{http_code}' "$url") && status=0 || status=$?
    # An FTP server has no 404: curl says 9 (no such folder, or refused) or 78
    # (no such file).
    case "$url $status" in
        ftp://*" 9"|ftp://*" 78") code=404 ;;
    esac
    case "$code" in
        2??) echo "ok    $url" ;;
        404|410) echo "::error::gone (${code}): $url"; gone=$((gone + 1)) ;;
        *) echo "::warning::unreachable (${code:-no answer}): $url" ;;
    esac
done <<<"$urls"

[ "$gone" -eq 0 ] || { echo "${gone} database URL(s) no longer exist"; exit 1; }
