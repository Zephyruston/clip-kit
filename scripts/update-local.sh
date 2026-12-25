#!/usr/bin/env bash
# Build the latest release binary, refresh the local user install, and restart
# the resident clip-kit service so the new binary becomes active.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
BIN_SRC="${REPO_ROOT}/target/release/clip-kit"
BIN_DEST="${HOME}/.local/bin/clip-kit"
SERVICE_UNIT="clip-kit-local"
WAIT_STEPS=50
DRY_RUN=0
DO_BUILD=1

usage() {
    cat <<'EOF'
Usage: scripts/update-local.sh [OPTIONS]

Build the latest release binary, refresh the user-level install
(~/.local/bin/clip-kit, GNOME extension, desktop entry, icon, autostart),
and restart the resident clip-kit service so the new binary is active.

Options:
  --no-build    Reuse the existing target/release/clip-kit binary
  --dry-run     Print planned actions without building, installing or restarting
  -h, --help    Show this help
EOF
}

log() { printf '[clip-kit-update] %s\n' "$*"; }

while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-build)
            DO_BUILD=0
            shift
            ;;
        --dry-run)
            DRY_RUN=1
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

if [[ "$DRY_RUN" -eq 1 ]]; then
    if [[ "$DO_BUILD" -eq 1 ]]; then
        log "would build release binary: cargo build --release --locked"
    else
        log "would reuse existing release binary: ${BIN_SRC}"
    fi
    "${SCRIPT_DIR}/install-gnome.sh" --binary "$BIN_SRC" --dry-run
    log "would restart the resident clip-kit service so ${BIN_DEST} is active"
    exit 0
fi

if [[ "$DO_BUILD" -eq 1 ]]; then
    log "building release binary"
    (cd -- "$REPO_ROOT" && cargo build --release --locked)
fi
if [[ ! -x "$BIN_SRC" ]]; then
    echo "clip-kit release binary not found: ${BIN_SRC} (run without --no-build)" >&2
    exit 1
fi

"${SCRIPT_DIR}/install-gnome.sh" --binary "$BIN_SRC"

wait_process_gone() {
    local i
    for ((i = 0; i < WAIT_STEPS; i++)); do
        if ! pgrep -x clip-kit >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.1
    done
    return 1
}

wait_process_started() {
    local i
    for ((i = 0; i < WAIT_STEPS; i++)); do
        if pgrep -x clip-kit >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.1
    done
    return 1
}

if pgrep -x clip-kit >/dev/null 2>&1; then
    log "stopping running clip-kit process"
    pkill -TERM -x clip-kit || true
    if ! wait_process_gone; then
        echo "running clip-kit process did not exit within 5s; not starting a duplicate" >&2
        exit 1
    fi
    log "stopped old clip-kit process"
else
    log "no running clip-kit process found"
fi

if command -v systemd-run >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
    env_args=()
    for var in HOME XDG_RUNTIME_DIR WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS \
        XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_SESSION_TYPE XDG_CURRENT_DESKTOP; do
        if [[ -n "${!var:-}" ]]; then
            env_args+=(-E "${var}=${!var}")
        fi
    done
    systemctl --user reset-failed "${SERVICE_UNIT}.service" 2>/dev/null || true
    systemd-run --user --quiet --collect --unit="$SERVICE_UNIT" \
        "${env_args[@]}" "$BIN_DEST"
    if ! wait_process_started; then
        echo "clip-kit failed to start via systemd-run (${SERVICE_UNIT}.service)" >&2
        exit 1
    fi
    if ! systemctl --user is-active --quiet "${SERVICE_UNIT}.service"; then
        echo "clip-kit started but ${SERVICE_UNIT}.service is not active" >&2
        exit 1
    fi
    log "started clip-kit via systemd user unit ${SERVICE_UNIT}.service"
elif command -v gtk-launch >/dev/null 2>&1; then
    gtk-launch org.clipkit.ClipKit
    if ! wait_process_started; then
        echo "clip-kit failed to start via gtk-launch" >&2
        exit 1
    fi
    log "started clip-kit via desktop launcher"
else
    echo "could not restart clip-kit automatically; run ${BIN_DEST} manually" >&2
    exit 1
fi
