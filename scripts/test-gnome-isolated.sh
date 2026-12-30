#!/usr/bin/env bash
# Run the isolated headless GNOME Shell bridge/CLI integration test (MOD-002..MOD-004).
# Everything runs in a private dbus session with temporary XDG directories so the
# real user session, dconf, extension directory and data directory are never touched.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

for tool in dbus-run-session gnome-shell glib-compile-schemas gsettings gjs python3 cargo xsel zenity; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "missing required tool: $tool" >&2
        exit 1
    fi
done
if ! python3 -c 'import gi; gi.require_version("Gio", "2.0"); from gi.repository import Gio' >/dev/null 2>&1; then
    echo "python3 PyGObject (gi) is required" >&2
    exit 1
fi

TMP="$(mktemp -d /tmp/clip-kit-isolated-XXXXXX)"
mkdir -p "$TMP/runtime" "$TMP/config" "$TMP/data" "$TMP/cache" "$TMP/bin"
chmod 700 "$TMP/runtime"
cleanup() {
    rm -rf -- "$TMP"
}
trap cleanup EXIT

# Real user locations captured before overriding XDG variables.
REAL_CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
REAL_DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
REAL_DCONF="${REAL_CONFIG_HOME}/dconf/user"
REAL_EXT_DIR="${REAL_DATA_HOME}/gnome-shell/extensions"
REAL_CLIP_DATA="${REAL_DATA_HOME}/clip-kit"
REAL_CLIP_AUTOSTART="${REAL_CONFIG_HOME}/autostart/clip-kit.desktop"

hash_file() {
    if [[ -f "$1" ]]; then
        sha256sum "$1" | awk '{print $1}'
    else
        echo "none"
    fi
}
hash_dir() {
    if [[ -d "$1" ]]; then
        find "$1" -type f -print0 | sort -z | xargs -0 -r sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
    else
        echo "none"
    fi
}
BEFORE_DCONF="$(hash_file "$REAL_DCONF")"
if ! BEFORE_ENABLED="$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null)"; then
    echo "[isolated] FAIL: cannot read real org.gnome.shell enabled-extensions; refusing vacuous isolation check" >&2
    exit 1
fi
REAL_EXT_STATE_BEFORE="$(hash_dir "${REAL_EXT_DIR}/clip-kit@local") $(hash_dir "${REAL_EXT_DIR}/clip-board@local")"
REAL_CLIP_STATE_BEFORE="$(hash_dir "$REAL_CLIP_DATA") $(hash_file "$REAL_CLIP_AUTOSTART")"

# Fail loudly if production code ever tries to invoke wl-copy / wl-paste.
for stub in wl-copy wl-paste; do
    cat >"$TMP/bin/$stub" <<EOF
#!/usr/bin/env bash
printf '%s %s\\n' "$stub" "\$*" >> "$TMP/forbidden-tools.log"
exit 1
EOF
    chmod +x "$TMP/bin/$stub"
done

cd -- "$REPO_ROOT"
echo "[isolated] running pure auto-paste accelerator/keybinding tests..."
gjs -m scripts/test_autopaste.js >"$TMP/autopaste-unit.log"
cat "$TMP/autopaste-unit.log"
echo "[isolated] building test targets and GPUI probe example..."
cargo test --locked --test gnome_bridge --no-run >/dev/null
cargo build --locked --bin clip-kit >/dev/null
cargo build --locked --example probe_window >/dev/null

set +e
env \
    XDG_RUNTIME_DIR="$TMP/runtime" \
    XDG_CONFIG_HOME="$TMP/config" \
    XDG_DATA_HOME="$TMP/data" \
    XDG_CACHE_HOME="$TMP/cache" \
    PATH="$TMP/bin:$PATH" \
    dbus-run-session -- \
    env CLIPKIT_ISOLATED_TMP="$TMP" CLIPKIT_REPO_ROOT="$REPO_ROOT" \
    python3 "${REPO_ROOT}/scripts/test_gnome_isolated.py"
TEST_RC=$?
set -e

AFTER_DCONF="$(hash_file "$REAL_DCONF")"
if ! AFTER_ENABLED="$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null)"; then
    echo "[isolated] FAIL: cannot read real enabled-extensions after test" >&2
    exit 1
fi
REAL_EXT_STATE_AFTER="$(hash_dir "${REAL_EXT_DIR}/clip-kit@local") $(hash_dir "${REAL_EXT_DIR}/clip-board@local")"
REAL_CLIP_STATE_AFTER="$(hash_dir "$REAL_CLIP_DATA") $(hash_file "$REAL_CLIP_AUTOSTART")"

FORBIDDEN_OK=yes
if [[ -s "$TMP/forbidden-tools.log" ]]; then
    FORBIDDEN_OK=NO
fi
DCONF_OK=no
[[ "$BEFORE_DCONF" == "$AFTER_DCONF" ]] && DCONF_OK=yes
ENABLED_OK=no
[[ "$BEFORE_ENABLED" == "$AFTER_ENABLED" ]] && ENABLED_OK=yes
EXT_OK=no
[[ "$REAL_EXT_STATE_BEFORE" == "$REAL_EXT_STATE_AFTER" ]] && EXT_OK=yes
REAL_CLIP_OK=no
[[ "$REAL_CLIP_STATE_BEFORE" == "$REAL_CLIP_STATE_AFTER" ]] && REAL_CLIP_OK=yes

echo "[isolated] real dconf hash unchanged: $DCONF_OK"
echo "[isolated] real enabled-extensions unchanged: $ENABLED_OK"
echo "[isolated] real extension dirs unchanged: $EXT_OK"
echo "[isolated] real clip-kit data/autostart unchanged: $REAL_CLIP_OK"
echo "[isolated] no wl-copy/wl-paste invoked: $FORBIDDEN_OK"

if [[ "$DCONF_OK" != yes || "$ENABLED_OK" != yes || "$EXT_OK" != yes || "$REAL_CLIP_OK" != yes || "$FORBIDDEN_OK" != yes ]]; then
    if [[ -s "$TMP/forbidden-tools.log" ]]; then
        cat "$TMP/forbidden-tools.log" >&2
    fi
    echo "[isolated] FAIL: isolation or no-wl-clipboard guarantee violated" >&2
    exit 1
fi
exit "$TEST_RC"