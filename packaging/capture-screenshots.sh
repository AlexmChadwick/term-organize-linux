#!/usr/bin/env bash
# Run in a private Xvfb and D-Bus session. Capture only the app window.
set -euo pipefail
out=${1:?output directory}
mkdir -p "$out"
profile=$(mktemp -d)
export TERMORGANIZE_DATA="$profile" GDK_BACKEND=x11 GSK_RENDERER=cairo
echo '{"preferences":{"hasCompletedOnboarding":true,"backgroundRefreshEnabled":false,"autoRefreshSeats":false}}' > "$profile/user.json"
"$CARGO_TARGET_DIR/release/termorganize" 'termorganize://search?q=biology' &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$profile"' EXIT
win=$(timeout 30 xdotool search --sync --onlyvisible --name '^Term Organize$' | head -1)
xdotool windowsize "$win" 1440 900 windowfocus "$win" mousemove 1550 980
sleep 3
import -window "$win" "$out/search.png"
xdotool key ctrl+2
sleep 2
import -window "$win" "$out/subjects.png"
xdotool key ctrl+5
sleep 2
import -window "$win" "$out/rooms.png"
