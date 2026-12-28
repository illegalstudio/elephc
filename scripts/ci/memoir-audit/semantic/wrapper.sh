#!/usr/bin/env bash
# Keep dependency, build script and compiler discovery invocations untouched.
set -euo pipefail
if [[ "${2:-}" == --crate-name ]]; then
    case "${3:-}" in
        elephc_crypto|elephc_pcntl|elephc_curl)
            MEMOIR_PROVIDER=1 exec "$MEMOIR_DRIVER" "$@" -Zmir-opt-level=0
            ;;
        elephc|elephc_magician|elephc_memoir)
            exec "$MEMOIR_DRIVER" "$@" -Zmir-opt-level=0
            ;;
        elephc_*)
            if [[ " ${MEMOIR_BRIDGES:-} " == *" $3 "* ]]; then
                exec "$MEMOIR_DRIVER" "$@" -Zmir-opt-level=0
            fi
            ;;
    esac
fi
exec "$@"
