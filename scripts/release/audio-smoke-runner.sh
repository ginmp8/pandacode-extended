#!/usr/bin/env bash
# Run under Cargo to preserve its working directory and dynamic-library environment.
set -euo pipefail
node "$(dirname "$0")/audio-smoke-identity.mjs" verify "$PANDACODE_AUDIO_RECEIPT" "$1"
exec "$@"
