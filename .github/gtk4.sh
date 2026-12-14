#!/bin/sh
# GTK 4's development files for the Linux jobs, which take half a minute to
# install. `start` installs them in the background, so they come down while
# the toolchain and the cache do; `wait` joins them before anything compiles.

log="$RUNNER_TEMP/gtk4.log"
status="$RUNNER_TEMP/gtk4.status"

case "$1" in
start)
    {
        sudo apt-get update &&
            sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libgtk-4-dev
        # Written whole, so `wait` never reads it half written.
        echo $? >"$status.part" && mv "$status.part" "$status"
    } >"$log" 2>&1 </dev/null &
    ;;
wait)
    # Ten minutes at most: a stuck apt-get fails here rather than at the
    # job's timeout.
    i=0
    until [ -f "$status" ] || [ "$i" -ge 600 ]; do
        sleep 1
        i=$((i + 1))
    done
    cat "$log"
    [ "$(cat "$status" 2>/dev/null)" = 0 ]
    ;;
*)
    echo "usage: $0 start|wait" >&2
    exit 2
    ;;
esac
