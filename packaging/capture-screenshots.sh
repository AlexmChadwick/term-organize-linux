#!/usr/bin/env bash
# Run in a private Xvfb and D-Bus session. Capture only the app window.
set -euo pipefail
out=${1:?output directory}
mkdir -p "$out"
profile=$(mktemp -d)
export TERMORGANIZE_DATA="$profile" GDK_BACKEND=x11 GSK_RENDERER=${GSK_RENDERER:-gl}
echo '{"preferences":{"hasCompletedOnboarding":true,"backgroundRefreshEnabled":false,"autoRefreshSeats":false}}' > "$profile/user.json"
"$CARGO_TARGET_DIR/release/termorganize" 'termorganize://search?q=PHYS%20115' &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$profile"' EXIT
win=$(timeout 30 xdotool search --sync --onlyvisible --name '^Term Organize$' | head -1)
xdotool windowsize "$win" 1440 900 windowfocus "$win" mousemove 1550 980
sleep 3
# PHYS 1156 has a short description and multiple lab sections.
xdotool mousemove --window "$win" 420 424 click 1 key --repeat 4 --delay 150 Down
xdotool mousemove --window "$win" 1020 355 click 1 mousemove 1550 980
sleep 2
import -strip -window "$win" "$out/search.png"
xdotool mousemove --window "$win" 90 138 click 1 mousemove 1550 980
sleep 1
# Select Accounting with the pointer so keyboard focus stays off the header.
xdotool mousemove --window "$win" 443 291 click 1 mousemove 1550 980
sleep 2
import -strip -window "$win" "$out/subjects.png"
