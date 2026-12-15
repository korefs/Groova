#!/bin/sh
# Keep the Cargo target name for packaging, but launch the player as Groova.
# Cargo also invokes this runner for tests and other binaries.
set -eu
case "$1" in
    */ytm-rs)
        bin=$1
        shift
        app=${bin%/*}/Groova
        if ! [ "$bin" -ef "$app" ]; then
            ln -f "$bin" "$app"
        fi
        exec "$app" "$@"
        ;;
    *) exec "$@" ;;
esac
