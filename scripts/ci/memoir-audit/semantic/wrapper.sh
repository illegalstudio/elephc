#!/usr/bin/env bash
# Keep dependency, build script and compiler discovery invocations untouched.
set -euo pipefail
if [[ "${2:-}" == --crate-name ]]; then
    case "${3:-}" in
        elephc|elephc_magician|elephc_memoir)
            exec "$MEMOIR_DRIVER" "$@" -Zmir-opt-level=0
            ;;
    esac
fi
exec "$@"
