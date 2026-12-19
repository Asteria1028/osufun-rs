#!/usr/bin/env bash
# Check the actual ELF dependencies, then launch in a private X11 display.
set -euo pipefail
exe=$1
floor=2.35
highest=$(readelf -W --version-info "$exe" | grep -oE 'GLIBC_[0-9.]+' |
    sed 's/^GLIBC_//' | sort -Vu | tail -1)
echo "Highest GLIBC symbol required by $exe is $highest"
if dpkg --compare-versions "$highest" gt "$floor"; then
    echo "Linux build exceeded glibc $floor" >&2
    exit 1
fi
dependencies=$(ldd "$exe")
echo "$dependencies"
if grep -q 'not found' <<< "$dependencies"; then exit 1; fi
export OSUFUN_HOME
OSUFUN_HOME=$(mktemp -d)
trap 'rm -rf -- "$OSUFUN_HOME"' EXIT
export XDG_RUNTIME_DIR="$OSUFUN_HOME/runtime"
mkdir -m700 "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY WAYLAND_SOCKET
xvfb-run -a -s "-screen 0 1440x960x24" bash -se -- "$exe" <<'SMOKE'
"$1" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for i in $(seq 1 30); do
    kill -0 "$pid"
    # The title contains Chinese text and cannot be converted in the C locale.
    # WM_CLASS comes from WindowOptions::app_id and survives locale changes.
    tree=$(LC_ALL=C.UTF-8 xwininfo -root -tree)
    if grep -F '("osufun" "osufun")' <<< "$tree"; then
        sleep 2
        kill -0 "$pid"
        exit 0
    fi
    sleep 1
done
echo "$tree" >&2
echo "No osu!fun window appeared" >&2
exit 1
SMOKE
