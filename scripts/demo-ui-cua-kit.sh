#!/usr/bin/env bash
# Drive the clip-kit GPUI panel with cua-kit using isolated XDG data.
# Screenshots and logs stay outside the repository (under /tmp and the cua-kit
# state directory).
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
BIN="${CLIPKIT_DEMO_BIN:-${REPO_ROOT}/target/debug/clip-kit}"
STATE_DIR="${CUA_KIT_STATE_DIR:-${XDG_RUNTIME_DIR}/cua-kit}"
APP_NAME="clipkit-ui"
DEMO_DIR="$(mktemp -d /tmp/clip-kit-ui-demo-XXXXXX)"
LOG="${STATE_DIR}/apps/${APP_NAME}/app.log"

ck() { cua-kit --no-notify --state-dir "$STATE_DIR" "$@"; }
clean_log() { sed 's/\x1b\[[0-9;]*m//g' "$LOG" 2>/dev/null; }
require_log() {
    local pattern="$1"
    local attempts="${2:-30}"
    for _ in $(seq 1 "$attempts"); do
        if clean_log | rg -q -- "$pattern"; then
            return 0
        fi
        sleep 0.1
    done
    echo "[demo] FAIL: app log missing pattern: $pattern" >&2
    exit 1
}
log_count() {
    clean_log | grep -c -- "$1" || true
}
extension_online() {
    local reply
    reply="$(gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.NameHasOwner org.clipkit.ClipKit.Extension 2>/dev/null || true)"
    [[ "$reply" == *"true"* ]]
}
shot() {
    local name="$1"
    ck screenshot --out "${DEMO_DIR}/${name}.png" | jq -r '.result.path' >/dev/null
}
click() { ck click "$1" "$2" >/dev/null; }
move() { ck move "$1" "$2" >/dev/null; }
key() { ck key "$1" >/dev/null; }
type_text() { ck type "$1" >/dev/null; }

ORIG_FCITX=""
FCITX_ACTIVE=0
cleanup() {
    ck app stop focus-test >/dev/null 2>&1 || true
    ck app stop "$APP_NAME" >/dev/null 2>&1 || true
    if [[ "$FCITX_ACTIVE" -eq 1 ]]; then
        if [[ "$ORIG_FCITX" == "2" ]]; then
            fcitx5-remote -o >/dev/null 2>&1 || true
        else
            fcitx5-remote -c >/dev/null 2>&1 || true
        fi
    fi
}
trap cleanup EXIT

for tool in cua-kit jq gdbus dbus-daemon python3 fcitx5-remote zenity; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "[demo] missing required tool: $tool" >&2
        exit 1
    }
done
if [[ ! -x "$BIN" ]]; then
    echo "[demo] clip-kit binary not found or not executable: $BIN" >&2
    exit 1
fi
if ! ck doctor | jq -e '.result.healthy == true' >/dev/null; then
    echo "[demo] cua-kit doctor is not healthy" >&2
    exit 1
fi

SCREEN_JSON="$(ck screen info)"
SCREEN_W="$(jq -r '.result.logical_width' <<<"$SCREEN_JSON")"
SCREEN_H="$(jq -r '.result.logical_height' <<<"$SCREEN_JSON")"
SCALE="$(jq -r '.result.scale' <<<"$SCREEN_JSON")"
if [[ "$SCALE" != "1" && "$SCALE" != "1.0" ]]; then
    echo "[demo] unsupported display scale: $SCALE" >&2
    exit 1
fi
LEFT=$(( (SCREEN_W - 480) / 2 ))
TOP=$(( (SCREEN_H - 620) / 2 ))
ROW_HEIGHT=30
SEARCH_X=$(( LEFT + 240 ))
SEARCH_Y=$(( TOP + 47 ))
SEARCH_CLEAR_X=$(( LEFT + 459 ))
FILTER_ALL_X=$(( LEFT + 38 ))
FILTER_TEXT_X=$(( LEFT + 100 ))
FILTER_IMAGE_X=$(( LEFT + 151 ))
FILTER_Y=$(( TOP + 76 ))
CLEAR_X=$(( LEFT + 385 ))
CLEAR_Y=$(( TOP + 16 ))
CLOSE_X=$(( LEFT + 450 ))
CLOSE_Y=$(( TOP + 16 ))
ROWHEADER=$(( TOP + 123 ))
ROW1_Y=$(( ROWHEADER + 15 ))
ROW2_Y=$(( ROWHEADER + ROW_HEIGHT + 15 ))
ROW_STAR_X=$(( LEFT + 436 ))
STATUS_Y=$(( TOP + 604 ))
echo "[demo] screen=${SCREEN_W}x${SCREEN_H} panel origin=(${LEFT},${TOP}) screenshots=${DEMO_DIR}"

ORIG_FCITX="$(fcitx5-remote 2>/dev/null || true)"
ck app stop "$APP_NAME" >/dev/null 2>&1 || true
rm -rf "${STATE_DIR}/apps/${APP_NAME}"
mkdir -p "${STATE_DIR}/apps/${APP_NAME}/xdg/"{data,config,cache,state}
chmod 700 "${STATE_DIR}/apps/${APP_NAME}" "${STATE_DIR}/apps/${APP_NAME}/xdg" \
    "${STATE_DIR}/apps/${APP_NAME}/xdg/"{data,config,cache,state}
python3 "${REPO_ROOT}/scripts/demo-seed.py" \
    --data-home "${STATE_DIR}/apps/${APP_NAME}/xdg/data" --items 500 --images 5

ck app launch --name "$APP_NAME" --cwd "$REPO_ROOT" \
    --env "RUST_LOG=info,clip_kit=debug,zbus=warn,tracing=warn" \
    --wait-ms 1500 -- "$BIN" | jq -e '.ok == true and .result.running == true' >/dev/null
for _ in $(seq 1 30); do
    if clean_log | rg -q 'core_ready'; then break; fi
    sleep 0.1
done
require_log 'core_ready'

echo "[demo] open panel and verify auto-focus"
"$BIN" toggle
sleep 0.9
shot 01-initial
require_log 'panel_activation" active=true'
require_log 'search_input_focused'
require_log 'ui_list_loaded" items=500 matched=500'

echo "[demo] search filtering"
type_text "hello"
sleep 0.4
shot 02-search-hello
require_log 'search_input_commit'
require_log 'ui_filter" items=500 matched=1'
click "$SEARCH_CLEAR_X" "$SEARCH_Y"
sleep 0.3
require_log 'ui_filter" items=500 matched=500'
type_text "zzz"
sleep 0.4
shot 02b-no-match
require_log 'ui_filter" items=500 matched=0'
click "$SEARCH_CLEAR_X" "$SEARCH_Y"
sleep 0.3
require_log 'ui_filter" items=500 matched=500'

echo "[demo] filter switching"
click "$FILTER_TEXT_X" "$FILTER_Y"
sleep 0.3
require_log 'ui_filter.*matched=495'
click "$FILTER_IMAGE_X" "$FILTER_Y"
sleep 0.3
shot 03-filter-images
require_log 'ui_filter.*matched=5'
click "$FILTER_ALL_X" "$FILTER_Y"
sleep 0.3
require_log 'ui_filter.*kind=All.*matched=500'

echo "[demo] keyboard navigation"
key Down
key Down
sleep 0.2
shot 04-nav-down
key End
sleep 0.2
shot 05-nav-end
key Home
key Page_Down
key Page_Up
key Up
sleep 0.2

echo "[demo] image hover preview"
move "$SEARCH_X" "$ROW1_Y"
sleep 0.5
shot 06-hover-preview
require_log 'ui_image_ready" kind=Preview'
move "$SEARCH_X" "$STATUS_Y"
sleep 0.4
shot 07-hover-cleared

echo "[demo] row pin button does not trigger row activation"
move "$ROW_STAR_X" "$ROW2_Y"
sleep 0.1
click "$ROW_STAR_X" "$ROW2_Y"
sleep 0.5
shot 08-pin-button
if clean_log | rg -q 'event="writeback"'; then
    echo "[demo] FAIL: pin button click triggered writeback" >&2
    exit 1
fi
move "$SEARCH_X" "$STATUS_Y"
sleep 0.2

echo "[demo] writeback path with offline extension"
if extension_online; then
    echo "[demo] WARN: extension is online; skipping offline writeback check to avoid modifying the real clipboard"
else
    require_log 'extension_status" online=false'
    key alt+1
    sleep 0.9
    shot 09-writeback-offline
    require_log 'event="writeback" write_id=1 ok=false'
fi

echo "[demo] delete selected item"
key Home
key Delete
sleep 0.5
shot 10-delete
require_log 'ui_list_loaded" items=499 matched=499'

echo "[demo] pin selected item before clear"
key ctrl+p
sleep 0.5
require_log 'ui_list_loaded" items=499 matched=499'

echo "[demo] two-step clear confirmation with timeout reset"
click "$CLEAR_X" "$CLEAR_Y"
sleep 0.25
shot 11-clear-armed
sleep 3.3
shot 12-clear-reset
click "$CLEAR_X" "$CLEAR_Y"
sleep 0.15
click "$CLEAR_X" "$CLEAR_Y"
sleep 0.6
shot 13-clear-confirmed
require_log 'ui_list_loaded" items=1 matched=1'

echo "[demo] delete remaining pinned item -> empty state"
key Delete
sleep 0.5
shot 14-empty
require_log 'ui_list_loaded" items=0 matched=0'

echo "[demo] Escape closes even with query content"
type_text "abc"
sleep 0.3
before_closed="$(log_count 'event="panel_closed"')"
key Escape
sleep 0.5
shot 15-esc-closed
after_closed="$(log_count 'event="panel_closed"')"
if [[ "$after_closed" -le "$before_closed" ]]; then
    echo "[demo] FAIL: Escape did not close the panel" >&2
    exit 1
fi

echo "[demo] close button"
"$BIN" toggle
sleep 0.8
require_log 'search_input_focused'
before_closed="$(log_count 'event="panel_closed"')"
click "$CLOSE_X" "$CLOSE_Y"
sleep 0.4
shot 16-close-button
after_closed="$(log_count 'event="panel_closed"')"
if [[ "$after_closed" -le "$before_closed" ]]; then
    echo "[demo] FAIL: close button did not close the panel" >&2
    exit 1
fi

echo "[demo] blur auto-close"
"$BIN" toggle
sleep 0.8
before_closed="$(log_count 'event="panel_closed"')"
ck app launch --name focus-test --wait-ms 800 -- zenity --info --text="focus-test" --title="focus test" >/dev/null
sleep 0.8
shot 17-blur-closed
require_log 'panel_activation" active=false'
after_closed="$(log_count 'event="panel_closed"')"
if [[ "$after_closed" -le "$before_closed" ]]; then
    echo "[demo] FAIL: blur did not close the panel" >&2
    exit 1
fi
ck app stop focus-test >/dev/null 2>&1 || true

echo "[demo] Chinese IME preedit + commit"
"$BIN" toggle
sleep 0.8
fcitx5-remote -o >/dev/null 2>&1 || true
FCITX_ACTIVE=1
click "$SEARCH_X" "$SEARCH_Y"
sleep 0.15
type_text "nihao"
sleep 0.5
shot 18-ime-preedit
require_log 'search_input_mark'
key space
sleep 0.5
shot 19-ime-commit
require_log 'search_input_commit" had_mark=true'
if [[ "$ORIG_FCITX" == "2" ]]; then
    fcitx5-remote -o >/dev/null 2>&1 || true
else
    fcitx5-remote -c >/dev/null 2>&1 || true
fi
FCITX_ACTIVE=0
before_closed="$(log_count 'event="panel_closed"')"
key Escape
sleep 0.4
shot 20-ime-closed
after_closed="$(log_count 'event="panel_closed"')"
if [[ "$after_closed" -le "$before_closed" ]]; then
    echo "[demo] FAIL: IME Escape did not close the panel" >&2
    exit 1
fi

echo "[demo] performance metrics (500 synthetic items)"
if ! python3 - "$LOG" <<'PY'
import json
import re
import sys

path = sys.argv[1]
text = open(path, "r", errors="replace").read()
text = re.sub(r"\x1b\[[0-9;]*m", "", text)

def ints(pattern):
    return [int(m.group(1)) for m in re.finditer(pattern, text)]

filter_us = ints(r'event="ui_filter".*duration_us=(\d+)')
render_us = ints(r'event="ui_render".*render_build_us=(\d+)')
row_us = ints(r'event="ui_render".*prev_row_us=(\d+)')
rows = ints(r'event="ui_render".*prev_rows=(\d+)')

def p95(values):
    if not values:
        return None
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(0.95 * (len(ordered) - 1)))]

def max_or_none(values):
    return max(values) if values else None

metrics = {
    "filter_us_max": max_or_none(filter_us),
    "filter_us_p95": p95(filter_us),
    "filter_count": len(filter_us),
    "render_build_us_max": max_or_none(render_us),
    "render_build_us_p95": p95(render_us),
    "render_count": len(render_us),
    "row_build_us_max": max_or_none(row_us),
    "row_build_us_p95": p95(row_us),
    "rendered_rows_max": max_or_none(rows),
}
errors = []
if len(filter_us) < 5:
    errors.append(f"too few ui_filter measurements: {len(filter_us)}")
if len(render_us) < 10:
    errors.append(f"too few ui_render measurements: {len(render_us)}")
for key in ("filter_us_max", "filter_us_p95", "render_build_us_max", "render_build_us_p95", "row_build_us_max", "row_build_us_p95"):
    value = metrics[key]
    if value is None:
        errors.append(f"missing metric: {key}")
    elif value > 16000:
        errors.append(f"{key}={value}us exceeds 16000us budget")
if metrics["rendered_rows_max"] is None:
    errors.append("missing rendered_rows_max")
elif metrics["rendered_rows_max"] > 40:
    errors.append(f"rendered_rows_max={metrics['rendered_rows_max']} exceeds virtualization bound")
if 'ui_list_loaded" items=500 matched=500' not in text:
    errors.append("500-item list load not observed")
print("[demo] metrics " + json.dumps(metrics, sort_keys=True))
if errors:
    for error in errors:
        print(f"[demo] FAIL: {error}", file=sys.stderr)
    sys.exit(1)
PY
then
    exit 1
fi

echo "[demo] stop app and verify clean exit"
ck app stop "$APP_NAME" | jq -e '.result.stopped == true' >/dev/null
if ck app status "$APP_NAME" | jq -e '.result.running == true' >/dev/null; then
    echo "[demo] FAIL: app still running after stop" >&2
    exit 1
fi
if ! clean_log | rg -q 'shutdown'; then
    echo "[demo] WARN: shutdown log line not observed" >&2
fi
echo "[demo] screenshots: ${DEMO_DIR}"
ls -1 "${DEMO_DIR}" | sed 's/^/[demo]   /'
echo "DEMO_UI_CHECKS_PASSED"