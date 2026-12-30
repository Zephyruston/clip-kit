#!/usr/bin/env bash
# Automated isolated checks for scripts/install-gnome.sh.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
cd -- "$REPO_ROOT"

cargo build --locked --bin clip-kit >/dev/null
BIN="${REPO_ROOT}/target/debug/clip-kit"

TMP="$(mktemp -d /tmp/clip-kit-install-test-XXXXXX)"
cleanup() { rm -rf -- "$TMP"; }
trap cleanup EXIT
mkdir -p "$TMP"/{home,runtime,config,data,cache,bin}
chmod 700 "$TMP/runtime"

REAL_CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
REAL_DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
REAL_DCONF="${REAL_CONFIG_HOME}/dconf/user"
hash_file() {
    if [[ -f "$1" ]]; then sha256sum "$1" | awk '{print $1}'; else echo none; fi
}
hash_dir() {
    if [[ -d "$1" ]]; then
        find "$1" -type f -print0 | sort -z | xargs -0 -r sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
    else
        echo none
    fi
}
BEFORE_DCONF="$(hash_file "$REAL_DCONF")"
BEFORE_ENABLED="$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null)"
BEFORE_REAL_DATA="$(hash_dir "${REAL_DATA_HOME}/clip-kit")"
BEFORE_REAL_AUTOSTART="$(hash_file "${REAL_CONFIG_HOME}/autostart/clip-kit.desktop")"

# gsettings failure stub: install script must not overwrite extension lists on read failure.
cat >"$TMP/bin/gsettings" <<'EOF'
#!/usr/bin/env bash
exit 1
EOF
chmod +x "$TMP/bin/gsettings"

set +e
env HOME="$TMP/home" XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config" \
    XDG_DATA_HOME="$TMP/data" XDG_CACHE_HOME="$TMP/cache" PATH="$TMP/bin:$PATH" \
    dbus-run-session -- bash -c '
set -euo pipefail
BIN="$1"
TMP="$2"
REPO="$3"
mkdir -p "$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local" \
    "$XDG_CONFIG_HOME/autostart"
printf "legacy extension file\n" >"$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local/legacy.marker"
printf "[Desktop Entry]\nType=Application\nName=clip-board\nExec=/bin/true\n" \
    >"$XDG_CONFIG_HOME/autostart/clip-board.desktop"
LEGACY_EXT_HASH="$(sha256sum "$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local/legacy.marker" | cut -d " " -f 1)"
LEGACY_AUTOSTART_HASH="$(sha256sum "$XDG_CONFIG_HOME/autostart/clip-board.desktop" | cut -d " " -f 1)"

echo "== gsettings failure must fail without touching config"
fail_log="$TMP/gsettings-fail.log"
if "$REPO/scripts/install-gnome.sh" --binary "$BIN" --dry-run >"$fail_log" 2>&1; then
    echo "expected dry-run to fail when gsettings fails" >&2
    exit 1
fi
rg -q "failed to read gsettings|refusing to modify" "$fail_log"
[[ ! -e "$TMP/home/.local/bin/clip-kit" ]]

# Replace stub gsettings with the real one from system PATH.
rm -f "$TMP/bin/gsettings"
SQ="$(printf "\\047")"
gsettings set org.gnome.shell enabled-extensions "[${SQ}keep@example.test${SQ}]"
gsettings set org.gnome.shell disabled-extensions "[${SQ}clip-kit@local${SQ}, ${SQ}other@disabled.test${SQ}]"
CB_PATH="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/"
CB_SCHEMA="org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:${CB_PATH}"
gsettings set "$CB_SCHEMA" name "ClipBoard"
gsettings set "$CB_SCHEMA" binding "<Super>v"
gsettings set "$CB_SCHEMA" command "true"
gsettings set org.gnome.settings-daemon.plugins.media-keys custom-keybindings "[${SQ}${CB_PATH}${SQ}]"

echo "== dry-run with legacy conflict"
out1=$("$REPO/scripts/install-gnome.sh" --binary "$BIN" --dry-run 2>&1)
printf "%s\n" "$out1" | rg "WARNING: legacy extension|dry-run complete|would install binary"
printf "%s\n" "$out1" | rg -q "legacy clip-board autostart"
printf "%s\n" "$out1" | rg -q "legacy ClipBoard shortcut"
printf "%s\n" "$out1" | rg -q "would write desktop entry .*/applications/org.clipkit.ClipKit.desktop"
printf "%s\n" "$out1" | rg -q "would install icon .*/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg"
printf "%s\n" "$out1" | rg -q "would refresh icon cache .*/icons/hicolor"
[[ ! -e "$HOME/.local/bin/clip-kit" ]]
[[ ! -d "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local" ]]
[[ ! -e "$XDG_CONFIG_HOME/autostart/clip-kit.desktop" ]]
[[ ! -e "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop" ]]
[[ ! -e "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg" ]]
! gsettings get org.gnome.shell enabled-extensions | rg -q "clip-kit@local"

echo "== install"
"$REPO/scripts/install-gnome.sh" --binary "$BIN" >/dev/null
test -x "$HOME/.local/bin/clip-kit"
test -f "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local/metadata.json"
test -f "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local/schemas/gschemas.compiled"
test -f "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local/icons/clip-kit-symbolic.svg"
schema_default=$(gsettings --schemadir "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local/schemas" get org.gnome.shell.extensions.clip-kit toggle-panel)
[[ "$schema_default" == *"<Super>v"* && "$schema_default" != *"Shift"* ]]
SCHEMADIR="$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local/schemas"
auto_paste_default=$(gsettings --schemadir "$SCHEMADIR" get org.gnome.shell.extensions.clip-kit auto-paste)
[[ "$auto_paste_default" == "true" ]]
default_paste_keybinding=$(gsettings --schemadir "$SCHEMADIR" get org.gnome.shell.extensions.clip-kit default-paste-keybinding)
[[ "$default_paste_keybinding" == *"<Control>v"* ]]
paste_keybindings=$(gsettings --schemadir "$SCHEMADIR" get org.gnome.shell.extensions.clip-kit paste-keybindings)
python3 -c "import ast,sys; items=ast.literal_eval(sys.argv[1]); assert \"kitty|<Shift><Control>v\" in items and \"Alacritty|<Shift><Control>v\" in items and \"org.gnome.Terminal|<Shift><Control>v\" in items and \"org.gnome.Ptyxis|<Shift><Control>v\" in items and \"xterm|<Shift><Insert>\" in items, items" "$paste_keybindings"
test -f "$XDG_CONFIG_HOME/autostart/clip-kit.desktop"
rg -q "^Exec=${HOME}/.local/bin/clip-kit$" "$XDG_CONFIG_HOME/autostart/clip-kit.desktop"
rg -q "^Icon=org.clipkit.ClipKit$" "$XDG_CONFIG_HOME/autostart/clip-kit.desktop"
rg -q "^NoDisplay=true$" "$XDG_CONFIG_HOME/autostart/clip-kit.desktop"
rg -q "^X-GNOME-Autostart-enabled=true$" "$XDG_CONFIG_HOME/autostart/clip-kit.desktop"
test -f "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
rg -q "^Name=clip-kit$" "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
rg -q "^Exec=${HOME}/.local/bin/clip-kit$" "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
rg -q "^Icon=org.clipkit.ClipKit$" "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
rg -q "^StartupWMClass=org.clipkit.ClipKit$" "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
rg -q "^NoDisplay=true$" "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop"
test -f "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg"
cmp -s "$REPO/assets/icons/org.clipkit.ClipKit.svg" "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg"
[[ ! -e "$XDG_DATA_HOME/dbus-1/services/org.clipkit.ClipKit.service" ]]
enabled=$(gsettings get org.gnome.shell enabled-extensions)
python3 -c "import ast,sys; items=ast.literal_eval(sys.argv[1]); assert \"keep@example.test\" in items and items.count(\"clip-kit@local\")==1, items" "$enabled"
disabled=$(gsettings get org.gnome.shell disabled-extensions)
python3 -c "import ast,sys; items=ast.literal_eval(sys.argv[1]); assert \"clip-kit@local\" not in items and \"other@disabled.test\" in items, items" "$disabled"
[[ "$(sha256sum "$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local/legacy.marker" | cut -d " " -f 1)" == "$LEGACY_EXT_HASH" ]]
[[ "$(sha256sum "$XDG_CONFIG_HOME/autostart/clip-board.desktop" | cut -d " " -f 1)" == "$LEGACY_AUTOSTART_HASH" ]]

echo "== reinstall idempotent"
"$REPO/scripts/install-gnome.sh" --binary "$BIN" >/dev/null
enabled=$(gsettings get org.gnome.shell enabled-extensions)
cnt=$(python3 -c "import ast,sys; print(ast.literal_eval(sys.argv[1]).count(\"clip-kit@local\"))" "$enabled")
[[ "$cnt" == "1" ]]
[[ "$(sha256sum "$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local/legacy.marker" | cut -d " " -f 1)" == "$LEGACY_EXT_HASH" ]]
[[ "$(sha256sum "$XDG_CONFIG_HOME/autostart/clip-board.desktop" | cut -d " " -f 1)" == "$LEGACY_AUTOSTART_HASH" ]]

echo "== uninstall"
"$REPO/scripts/install-gnome.sh" --uninstall >/dev/null
[[ ! -d "$XDG_DATA_HOME/gnome-shell/extensions/clip-kit@local" ]]
[[ ! -f "$XDG_CONFIG_HOME/autostart/clip-kit.desktop" ]]
[[ ! -f "$XDG_DATA_HOME/applications/org.clipkit.ClipKit.desktop" ]]
[[ ! -f "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg" ]]
test -x "$HOME/.local/bin/clip-kit"
enabled=$(gsettings get org.gnome.shell enabled-extensions)
python3 -c "import ast,sys; items=ast.literal_eval(sys.argv[1]); assert \"clip-kit@local\" not in items and \"keep@example.test\" in items, items" "$enabled"
disabled=$(gsettings get org.gnome.shell disabled-extensions)
python3 -c "import ast,sys; items=ast.literal_eval(sys.argv[1]); assert \"clip-kit@local\" not in items and \"other@disabled.test\" in items, items" "$disabled"
[[ "$(sha256sum "$XDG_DATA_HOME/gnome-shell/extensions/clip-board@local/legacy.marker" | cut -d " " -f 1)" == "$LEGACY_EXT_HASH" ]]
[[ "$(sha256sum "$XDG_CONFIG_HOME/autostart/clip-board.desktop" | cut -d " " -f 1)" == "$LEGACY_AUTOSTART_HASH" ]]
echo "ALL_INSTALL_CHECKS_PASSED"
' _ "$BIN" "$TMP" "$REPO_ROOT"
RC=$?
set -e

AFTER_DCONF="$(hash_file "$REAL_DCONF")"
AFTER_ENABLED="$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null)"
AFTER_REAL_DATA="$(hash_dir "${REAL_DATA_HOME}/clip-kit")"
AFTER_REAL_AUTOSTART="$(hash_file "${REAL_CONFIG_HOME}/autostart/clip-kit.desktop")"
DCONF_OK=no; [[ "$BEFORE_DCONF" == "$AFTER_DCONF" ]] && DCONF_OK=yes
ENABLED_OK=no; [[ "$BEFORE_ENABLED" == "$AFTER_ENABLED" ]] && ENABLED_OK=yes
REAL_DATA_OK=no; [[ "$BEFORE_REAL_DATA" == "$AFTER_REAL_DATA" ]] && REAL_DATA_OK=yes
REAL_AUTOSTART_OK=no; [[ "$BEFORE_REAL_AUTOSTART" == "$AFTER_REAL_AUTOSTART" ]] && REAL_AUTOSTART_OK=yes
echo "[install-test] real dconf unchanged: $DCONF_OK; real enabled unchanged: $ENABLED_OK; real data dir unchanged: $REAL_DATA_OK; real autostart unchanged: $REAL_AUTOSTART_OK"
if [[ "$RC" -ne 0 || "$DCONF_OK" != yes || "$ENABLED_OK" != yes || "$REAL_DATA_OK" != yes || "$REAL_AUTOSTART_OK" != yes ]]; then
    echo "[install-test] FAIL" >&2
    exit 1
fi
echo "[install-test] PASS"