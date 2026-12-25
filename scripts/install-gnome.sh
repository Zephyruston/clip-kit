#!/usr/bin/env bash
# User-level installer for clip-kit on GNOME Wayland.
# Installs the release binary, the GNOME Shell extension (with compiled schema),
# the application desktop entry/icon and XDG autostart. No root required.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
if [[ -d "${SCRIPT_DIR}/extension" && -d "${SCRIPT_DIR}/assets" ]]; then
    REPO_ROOT="$SCRIPT_DIR"
else
    REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
fi

BIN_SRC="${REPO_ROOT}/target/release/clip-kit"
if [[ ! -f "$BIN_SRC" && -f "${REPO_ROOT}/clip-kit" ]]; then
    BIN_SRC="${REPO_ROOT}/clip-kit"
fi
DRY_RUN=0
UNINSTALL=0

EXT_UUID="clip-kit@local"
LEGACY_EXT_UUID="clip-board@local"
BIN_DEST="${HOME}/.local/bin/clip-kit"
DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
EXT_SRC="${REPO_ROOT}/extension/${EXT_UUID}"
EXT_DEST="${DATA_HOME}/gnome-shell/extensions/${EXT_UUID}"
AUTOSTART_FILE="${CONFIG_HOME}/autostart/clip-kit.desktop"
APP_ID="org.clipkit.ClipKit"
APP_DESKTOP_FILE="${DATA_HOME}/applications/${APP_ID}.desktop"
APP_ICON_NAME="${APP_ID}"
APP_ICON_SRC="${REPO_ROOT}/assets/icons/${APP_ICON_NAME}.svg"
APP_ICON_DEST="${DATA_HOME}/icons/hicolor/scalable/apps/${APP_ICON_NAME}.svg"

usage() {
    cat <<'EOF'
Usage: scripts/install-gnome.sh [OPTIONS]

Install (or uninstall) clip-kit for the current user on GNOME Wayland.

Options:
  --binary PATH     Source clip-kit binary (default: target/release/clip-kit, or ./clip-kit in a release archive)
  --dry-run         Print planned actions and conflict warnings without writing
  --uninstall       Remove the extension and autostart files
  -h, --help        Show this help

After installing or updating the extension, log out and back in once so GNOME
Shell loads the new extension. Existing clip-board extension/hotkey conflicts
are reported only; this script never modifies old clip-board settings or data.
EOF
}

log() { printf '[clip-kit-install] %s\n' "$*"; }
warn() { printf '[clip-kit-install] WARNING: %s\n' "$*" >&2; }

while [[ $# -gt 0 ]]; do
    case "$1" in
        --binary)
            [[ $# -ge 2 ]] || { echo "missing value for --binary" >&2; exit 2; }
            BIN_SRC="$2"
            shift 2
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        --uninstall)
            UNINSTALL=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if ! command -v python3 >/dev/null 2>&1; then
    echo "python3 is required" >&2
    exit 1
fi
if ! command -v gsettings >/dev/null 2>&1; then
    echo "gsettings is required" >&2
    exit 1
fi

quote_desktop_exec() {
    local value="$1"
    value="${value//%/%%}"
    if [[ "$value" =~ [[:space:]\"\'\\\$\`] ]]; then
        value="${value//\\/\\\\}"
        value="${value//\"/\\\"}"
        value="${value//\`/\\\`}"
        value="${value//\$/\\\$}"
        printf '"%s"' "$value"
    else
        printf '%s' "$value"
    fi
}

write_file() {
    local path="$1"
    local content="$2"
    if [[ "$DRY_RUN" -eq 1 ]]; then
        log "would write file: $path"
        return 0
    fi
    local dir
    dir="$(dirname -- "$path")"
    mkdir -p -- "$dir"
    local tmp
    tmp="$(mktemp "${path}.XXXXXX")"
    if ! printf '%s' "$content" >"$tmp"; then
        rm -f -- "$tmp"
        return 1
    fi
    chmod 0644 -- "$tmp"
    mv -f -- "$tmp" "$path"
}

gsettings_read_required() {
    local schema="$1"
    local key="$2"
    local value
    if ! value="$(gsettings get "$schema" "$key" 2>/dev/null)"; then
        echo "failed to read gsettings ${schema} ${key}" >&2
        return 1
    fi
    if [[ -z "$value" ]]; then
        echo "empty gsettings value for ${schema} ${key}" >&2
        return 1
    fi
    printf '%s' "$value"
}

update_extension_list() {
    local action="$1"
    local key="$2"
    local raw
    if ! raw="$(gsettings_read_required org.gnome.shell "$key")"; then
        return 1
    fi
    local updated
    if ! updated="$(ACTION="$action" RAW="$raw" UUID="$EXT_UUID" python3 - <<'PY'
import ast, os, sys
raw = os.environ.get("RAW", "").strip()
if raw.startswith("@as"):
    raw = raw[3:].strip()
try:
    parsed = ast.literal_eval(raw)
except Exception:
    sys.exit(1)
if not isinstance(parsed, (list, tuple)) or any(not isinstance(item, str) for item in parsed):
    sys.exit(1)
items = list(parsed)
uuid = os.environ["UUID"]
action = os.environ["ACTION"]
if action == "add" and uuid not in items:
    items.append(uuid)
if action == "remove":
    items = [item for item in items if item != uuid]
print("[" + ", ".join(repr(item) for item in items) + "]")
PY
)"; then
        echo "failed to parse org.gnome.shell ${key}; refusing to modify it" >&2
        return 1
    fi
    if [[ "$DRY_RUN" -eq 1 ]]; then
        log "would set org.gnome.shell ${key} -> ${updated}"
        return 0
    fi
    if ! gsettings set org.gnome.shell "$key" "$updated" 2>/dev/null; then
        warn "failed to update org.gnome.shell ${key}"
        return 1
    fi
    log "updated org.gnome.shell ${key}"
}

refresh_icon_cache() {
    local theme_dir="${DATA_HOME}/icons/hicolor"
    if ! command -v gtk-update-icon-cache >/dev/null 2>&1; then
        warn "gtk-update-icon-cache not found; icon cache not refreshed (re-login may be required)"
        return 0
    fi
    if [[ "$DRY_RUN" -eq 1 ]]; then
        log "would refresh icon cache ${theme_dir}"
        return 0
    fi
    if gtk-update-icon-cache -f -t "$theme_dir" >/dev/null 2>&1; then
        log "refreshed icon cache ${theme_dir}"
    else
        warn "failed to refresh icon cache ${theme_dir}; icon may not appear until re-login"
    fi
}

check_conflicts() {
    if [[ -d "${DATA_HOME}/gnome-shell/extensions/${LEGACY_EXT_UUID}" ]]; then
        warn "legacy extension ${LEGACY_EXT_UUID} is installed; its hotkey/panel may conflict (not modified)"
    fi
    if [[ -f "${CONFIG_HOME}/autostart/clip-board.desktop" ]]; then
        warn "legacy clip-board autostart exists at ${CONFIG_HOME}/autostart/clip-board.desktop (not modified)"
    fi
    if command -v pgrep >/dev/null 2>&1 && pgrep -x clip-board >/dev/null 2>&1; then
        warn "legacy clip-board process is running; it may compete for the clipboard/hotkey (not stopped)"
    fi
    local paths_raw
    if ! paths_raw="$(gsettings get org.gnome.settings-daemon.plugins.media-keys custom-keybindings 2>/dev/null)"; then
        warn "could not read custom-keybindings; skipping shortcut conflict check"
        return 0
    fi
    local parsed
    if ! parsed="$(RAW="$paths_raw" python3 - <<'PY'
import ast, os, subprocess
raw = os.environ.get("RAW", "").strip()
if raw.startswith("@as"):
    raw = raw[3:].strip()
try:
    paths = list(ast.literal_eval(raw)) if raw else []
except Exception:
    paths = []
for path in paths:
    if not isinstance(path, str):
        continue
    schema = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:" + path
    def get(key):
        try:
            out = subprocess.run(["gsettings", "get", schema, key], capture_output=True, text=True, timeout=3)
            return out.stdout.strip().strip("'\"") if out.returncode == 0 else ""
        except Exception:
            return ""
    name = get("name")
    binding = get("binding")
    if name:
        print(f"{name}\t{binding}\t{path}")
PY
)"; then
        warn "could not parse custom-keybindings; skipping shortcut conflict check"
        return 0
    fi
    if [[ -n "$parsed" ]]; then
        while IFS=$'\t' read -r name binding path; do
            [[ -n "$name" ]] || continue
            if [[ "$name" == "ClipBoard" ]] && [[ "$binding" == "<Super>v" ]]; then
                warn "legacy ClipBoard shortcut (${binding}) at ${path} may conflict with Super+V (not modified)"
            elif [[ "$binding" == "<Super>v" ]]; then
                warn "existing shortcut '${name}' uses ${binding} at ${path}; may conflict with clip-kit (not modified)"
            fi
        done <<<"$parsed"
    fi
}

install_all() {
    if [[ "$DRY_RUN" -eq 0 && ! -f "$BIN_SRC" ]]; then
        echo "clip-kit binary not found: ${BIN_SRC} (run 'make build' or pass --binary PATH)" >&2
        exit 1
    fi
    if [[ "$DRY_RUN" -eq 1 && ! -f "$BIN_SRC" ]]; then
        warn "clip-kit binary not found: ${BIN_SRC} (a real install would fail)"
    fi
    if [[ ! -f "${EXT_SRC}/metadata.json" || ! -d "${EXT_SRC}/schemas" ]]; then
        echo "extension source is incomplete: ${EXT_SRC}" >&2
        exit 1
    fi
    if [[ ! -f "${APP_ICON_SRC}" ]]; then
        echo "application icon source is missing: ${APP_ICON_SRC}" >&2
        exit 1
    fi
    if [[ "$DRY_RUN" -eq 0 ]] && ! command -v glib-compile-schemas >/dev/null 2>&1; then
        echo "glib-compile-schemas is required (package glib2)" >&2
        exit 1
    fi

    log "installing for user ${USER:-$(id -un)}"
    check_conflicts

    if [[ "$DRY_RUN" -eq 1 ]]; then
        log "would install binary ${BIN_SRC} -> ${BIN_DEST}"
        log "would replace extension ${EXT_DEST}"
        log "would compile schemas in ${EXT_DEST}/schemas"
        log "would write desktop entry ${APP_DESKTOP_FILE}"
        log "would install icon ${APP_ICON_DEST}"
        refresh_icon_cache
        log "would write autostart ${AUTOSTART_FILE}"
        update_extension_list add enabled-extensions
        update_extension_list remove disabled-extensions
        log "dry-run complete; no files or settings were changed"
        return 0
    fi

    mkdir -p -- "$(dirname -- "$BIN_DEST")"
    install -m 0755 -- "$BIN_SRC" "$BIN_DEST"
    log "installed binary to ${BIN_DEST}"

    local ext_parent
    ext_parent="$(dirname -- "$EXT_DEST")"
    mkdir -p -- "$ext_parent"
    local tmp_ext
    tmp_ext="$(mktemp -d "${EXT_DEST}.XXXXXX")"
    if ! cp -a -- "${EXT_SRC}/." "$tmp_ext/"; then
        rm -rf -- "$tmp_ext"
        echo "failed to copy extension files" >&2
        exit 1
    fi
    if ! glib-compile-schemas --strict "${tmp_ext}/schemas"; then
        rm -rf -- "$tmp_ext"
        echo "failed to compile extension schemas" >&2
        exit 1
    fi
    rm -rf -- "$EXT_DEST"
    mv -- "$tmp_ext" "$EXT_DEST"
    log "installed extension to ${EXT_DEST}"

    local exec_cmd
    exec_cmd="$(quote_desktop_exec "$BIN_DEST")"
    # GNOME Shell matches Wayland windows by app_id to this desktop file to
    # resolve the app name and icon in overview/switchers.
    local desktop_content
    desktop_content="[Desktop Entry]
Type=Application
Name=clip-kit
Comment=GNOME Wayland clipboard history panel
Exec=${exec_cmd}
Icon=${APP_ICON_NAME}
Terminal=false
NoDisplay=true
StartupWMClass=${APP_ID}
Categories=Utility;
"
    write_file "$APP_DESKTOP_FILE" "$desktop_content"
    log "wrote desktop entry ${APP_DESKTOP_FILE}"

    local icon_content
    icon_content="$(<"$APP_ICON_SRC")"$'\n'
    write_file "$APP_ICON_DEST" "$icon_content"
    log "installed icon ${APP_ICON_DEST}"
    refresh_icon_cache

    local autostart_content
    autostart_content="[Desktop Entry]
Type=Application
Name=clip-kit
Comment=GNOME Wayland clipboard history panel
Exec=${exec_cmd}
Icon=${APP_ICON_NAME}
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
"
    write_file "$AUTOSTART_FILE" "$autostart_content"
    log "wrote autostart ${AUTOSTART_FILE}"

    update_extension_list add enabled-extensions
    update_extension_list remove disabled-extensions

    cat <<EOF
[clip-kit-install] done.
[clip-kit-install] Log out and back in once so GNOME Shell loads ${EXT_UUID}.
[clip-kit-install] Then press Super+V to toggle the panel.
EOF
}

uninstall_all() {
    if [[ "$DRY_RUN" -eq 1 ]]; then
        log "would remove extension ${EXT_DEST}"
        update_extension_list remove enabled-extensions
        update_extension_list remove disabled-extensions
        log "would remove ${APP_DESKTOP_FILE}"
        log "would remove ${APP_ICON_DEST}"
        refresh_icon_cache
        log "would remove ${AUTOSTART_FILE}"
        log "dry-run complete; no files or settings were changed"
        return 0
    fi
    rm -rf -- "$EXT_DEST"
    update_extension_list remove enabled-extensions
    update_extension_list remove disabled-extensions
    rm -f -- "$APP_DESKTOP_FILE" "$APP_ICON_DEST"
    refresh_icon_cache
    rm -f -- "$AUTOSTART_FILE"
    cat <<EOF
[clip-kit-install] uninstalled extension, desktop entry, icon and autostart.
[clip-kit-install] Kept binary ${BIN_DEST} and user data under ${DATA_HOME}/clip-kit.
[clip-kit-install] Log out and back in to finish removing the extension from GNOME Shell.
EOF
}

if [[ "$UNINSTALL" -eq 1 ]]; then
    uninstall_all
else
    install_all
fi