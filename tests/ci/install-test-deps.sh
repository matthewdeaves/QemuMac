#!/usr/bin/env bash
#
# Install what `cargo test` needs, on either platform.
#
set -euo pipefail

case "$(uname -s)" in
    Linux)
        sudo apt-get update
        sudo apt-get install -y lsof zip hfsutils
        ;;
    Darwin)
        # zip and lsof ship with the macOS runner image.
        brew install hfsutils
        ;;
    *)
        echo "unsupported OS: $(uname -s)" >&2
        exit 1
        ;;
esac
