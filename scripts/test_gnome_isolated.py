#!/usr/bin/env python3
"""Isolated headless GNOME Shell integration harness for MOD-002..MOD-004.

Run via scripts/test-gnome-isolated.sh (which exports temporary XDG directories
before starting dbus-run-session)."""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
gi.require_version("GLib", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

TMP = os.environ["CLIPKIT_ISOLATED_TMP"]
REPO_ROOT = os.environ["CLIPKIT_REPO_ROOT"]
EXT_UUID = "clip-kit@local"
EXT_BUS_NAME = "org.clipkit.ClipKit.Extension"

env = os.environ.copy()
env["XDG_RUNTIME_DIR"] = os.path.join(TMP, "runtime")
env["XDG_CONFIG_HOME"] = os.path.join(TMP, "config")
env["XDG_DATA_HOME"] = os.path.join(TMP, "data")
env["XDG_CACHE_HOME"] = os.path.join(TMP, "cache")
env["WAYLAND_DISPLAY"] = "wayland-0"
env.pop("DISPLAY", None)
env.pop("WAYLAND_SOCKET", None)

results = []


def record(name, ok, detail=""):
    results.append({"name": name, "ok": bool(ok), "detail": detail})
    print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)


def wait_for(predicate, timeout=20.0, interval=0.2):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            value = predicate()
        except Exception:
            value = None
        if value:
            return value
        time.sleep(interval)
    return None


def setup_extension():
    ext_dir = os.path.join(
        env["XDG_DATA_HOME"], "gnome-shell", "extensions", EXT_UUID
    )
    shutil.rmtree(ext_dir, ignore_errors=True)
    shutil.copytree(os.path.join(REPO_ROOT, "extension", EXT_UUID), ext_dir)
    subprocess.run(
        ["glib-compile-schemas", "--strict", os.path.join(ext_dir, "schemas")],
        check=True,
        env=env,
        capture_output=True,
    )
    subprocess.run(
        ["gsettings", "set", "org.gnome.shell", "enabled-extensions", f"['{EXT_UUID}']"],
        check=True,
        env=env,
    )
    subprocess.run(
        ["gsettings", "set", "org.gnome.shell", "disable-user-extensions", "false"],
        check=True,
        env=env,
    )
    return ext_dir


def bus_has_name(name):
    try:
        conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        reply = conn.call_sync(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            GLib.Variant("(s)", (name,)),
            None,
            Gio.DBusCallFlags.NONE,
            1000,
            None,
        )
        return bool(reply.unpack()[0])
    except Exception:
        return False


def read_text(path):
    try:
        with open(path, "r", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def main():
    shell_log_path = os.path.join(TMP, "shell.log")
    service_log_path = os.path.join(TMP, "service.log")
    shell_log = open(shell_log_path, "wb")
    probe_log_path = os.path.join(TMP, "probe.log")
    probe_log = open(probe_log_path, "wb")
    zenity_log = open(os.path.join(TMP, "zenity.log"), "wb")
    service_log = None

    ext_dir = setup_extension()
    schema_dir = os.path.join(ext_dir, "schemas")

    def call_extension(method, signature=None, args=None):
        conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        payload = GLib.Variant(signature, args) if signature else None
        return conn.call_sync(
            EXT_BUS_NAME,
            "/org/clipkit/ClipKit/Extension",
            "org.clipkit.ClipKit.Extension",
            method,
            payload,
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            5000,
            None,
        ).unpack()[0]

    def gsettings_get(key):
        out = subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "get",
                "org.gnome.shell.extensions.clip-kit",
                key,
            ],
            env=env,
            capture_output=True,
            text=True,
            check=True,
        )
        return out.stdout.strip()

    auto_paste_default = gsettings_get("auto-paste")
    default_paste_keybinding = gsettings_get("default-paste-keybinding")
    paste_bindings_default = gsettings_get("paste-keybindings")
    record(
        "schema_autopaste_defaults",
        auto_paste_default == "true"
        and default_paste_keybinding == "'<Control>v'"
        and "kitty|<Shift><Control>v" in paste_bindings_default
        and "xterm|<Shift><Insert>" in paste_bindings_default,
        f"auto_paste={auto_paste_default} default={default_paste_keybinding}",
    )

    shell = subprocess.Popen(
        ["gnome-shell", "--wayland", "--headless", "--virtual-monitor", "1280x800"],
        env=env,
        stdout=shell_log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    procs = [shell]
    try:
        sock = wait_for(
            lambda: os.path.exists(os.path.join(env["XDG_RUNTIME_DIR"], "wayland-0")),
            timeout=20,
        )
        record("headless_shell_wayland_socket", sock, env["XDG_RUNTIME_DIR"])

        ext_ready = wait_for(lambda: bus_has_name(EXT_BUS_NAME), timeout=20)
        record("production_extension_loaded", ext_ready, EXT_BUS_NAME)
        if not ext_ready:
            shell_log.flush()
            print("--- shell.log tail ---")
            print("\n".join(read_text(shell_log_path).splitlines()[-60:]))
            return

        # Wait a moment for the enable-time log line and check keybinding registration.
        keybinding_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] extension enabled keybinding=true allowed=3",
                read_text(shell_log_path),
            ),
            timeout=5,
            interval=0.1,
        )
        record(
            "keybinding_registered",
            keybinding_log,
            "[clip-kit] extension enabled keybinding=true allowed=3"
            if keybinding_log
            else read_text(shell_log_path)[-500:],
        )

        indicator_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] tray indicator ready",
                read_text(shell_log_path),
            ),
            timeout=5,
            interval=0.1,
        )
        record(
            "tray_indicator_added",
            indicator_log,
            "[clip-kit] tray indicator ready"
            if indicator_log
            else read_text(shell_log_path)[-500:],
        )

        # Protocol v2 + auto-paste config D-Bus interface (MOD-006 / IMP-018).
        try:
            info = json.loads(call_extension("GetInfo"))
            info_protocol = info.get("protocol")
        except Exception as exc:  # noqa: BLE001
            info_protocol = None
        record("extension_protocol_v2", info_protocol == 2, f"protocol={info_protocol}")

        try:
            get_initial = json.loads(call_extension("GetAutoPasteConfig"))
            set_valid = json.loads(
                call_extension(
                    "SetAutoPasteConfig",
                    "(bsas)",
                    (
                        False,
                        "<Shift><Insert>",
                        ["kitty|<Shift><Control>v", "xterm|<Shift><Insert>"],
                    ),
                )
            )
            get_after_set = json.loads(call_extension("GetAutoPasteConfig"))
            schema_auto = gsettings_get("auto-paste")
            schema_default = gsettings_get("default-paste-keybinding")
            schema_bindings = gsettings_get("paste-keybindings")
            set_bad_shortcut = json.loads(
                call_extension(
                    "SetAutoPasteConfig",
                    "(bsas)",
                    (True, "bad-shortcut", ["kitty|<Shift><Control>v"]),
                )
            )
            set_bad_bindings = json.loads(
                call_extension(
                    "SetAutoPasteConfig",
                    "(bsas)",
                    (True, "<Control>v", ["no-separator"]),
                )
            )
            get_after_reject = json.loads(call_extension("GetAutoPasteConfig"))
            schema_unchanged = (
                gsettings_get("auto-paste") == "false"
                and gsettings_get("default-paste-keybinding") == "'<Shift><Insert>'"
            )
            restore_defaults = json.loads(
                call_extension(
                    "SetAutoPasteConfig",
                    "(bsas)",
                    (
                        True,
                        "<Control>v",
                        [
                            "kitty|<Shift><Control>v",
                            "Alacritty|<Shift><Control>v",
                            "org.gnome.Terminal|<Shift><Control>v",
                            "org.gnome.Ptyxis|<Shift><Control>v",
                            "xterm|<Shift><Insert>",
                        ],
                    ),
                )
            )
            get_restored = json.loads(call_extension("GetAutoPasteConfig"))
            config_error = None
        except Exception as exc:  # noqa: BLE001
            get_initial = set_valid = get_after_set = get_after_reject = None
            set_bad_shortcut = set_bad_bindings = restore_defaults = get_restored = None
            schema_auto = schema_default = schema_bindings = ""
            schema_unchanged = False
            config_error = str(exc)
        record(
            "config_dbus_get_and_set_roundtrip",
            config_error is None
            and get_initial
            and get_initial.get("ok") is True
            and get_initial.get("config", {}).get("auto_paste") is True
            and get_initial.get("config", {}).get("default_paste_keybinding") == "<Control>v"
            and "xterm|<Shift><Insert>"
            in get_initial.get("config", {}).get("paste_keybindings", [])
            and set_valid.get("ok") is True
            and get_after_set.get("config", {}).get("auto_paste") is False
            and get_after_set.get("config", {}).get("default_paste_keybinding")
            == "<Shift><Insert>"
            and get_after_set.get("config", {}).get("paste_keybindings")
            == ["kitty|<Shift><Control>v", "xterm|<Shift><Insert>"]
            and schema_auto == "false"
            and schema_default == "'<Shift><Insert>'"
            and "kitty|<Shift><Control>v" in schema_bindings
            and "xterm|<Shift><Insert>" in schema_bindings,
            f"error_occurred={config_error is not None} set_ok={bool(set_valid and set_valid.get('ok'))} "
            f"after_ok={bool(get_after_set and get_after_set.get('ok'))} "
            f"auto={schema_auto} default={schema_default}",
        )
        record(
            "config_dbus_rejects_invalid_without_writing",
            config_error is None
            and set_bad_shortcut == {"ok": False, "error": "invalid_shortcut"}
            and set_bad_bindings == {"ok": False, "error": "invalid_bindings"}
            and schema_unchanged
            and get_after_reject.get("config", {}).get("auto_paste") is False
            and get_after_reject.get("config", {}).get("default_paste_keybinding")
            == "<Shift><Insert>"
            and restore_defaults.get("ok") is True
            and get_restored.get("config", {}).get("auto_paste") is True
            and get_restored.get("config", {}).get("default_paste_keybinding")
            == "<Control>v"
            and len(get_restored.get("config", {}).get("paste_keybindings", [])) == 5,
            f"shortcut_code={set_bad_shortcut.get('error')} bindings_code={set_bad_bindings.get('error')} "
            f"schema_unchanged={schema_unchanged} "
            f"restore_ok={bool(restore_defaults and restore_defaults.get('ok'))} "
            f"restored_count={len((get_restored or {}).get('config', {}).get('paste_keybindings', []))}",
        )

        # auto-paste defaults to true; with no previous focus target the
        # extension must log no_target, skip injection, and keep working.
        spool_dir = os.path.join(env["XDG_RUNTIME_DIR"], "clip-kit", "spool")
        os.makedirs(spool_dir, mode=0o700, exist_ok=True)
        autopaste_path = os.path.join(spool_dir, "s-900-abcdef0123456789.bin")
        autopaste_payload = "AUTOPASTE_NO_TARGET_MARKER"
        autopaste_bytes = autopaste_payload.encode("utf-8")
        with open(autopaste_path, "wb") as handle:
            handle.write(autopaste_bytes)
        os.chmod(autopaste_path, 0o600)
        conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        try:
            autopaste_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    ("text/plain;charset=utf-8", len(autopaste_bytes), autopaste_path, 900),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            autopaste_error = None
        except Exception as exc:  # noqa: BLE001
            autopaste_value = None
            autopaste_error = str(exc)
        no_target_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] auto_paste write_id=900 ok=false reason=no_target",
                read_text(shell_log_path),
            ),
            timeout=3,
            interval=0.1,
        )
        record(
            "autopaste_no_target_skips",
            autopaste_error is None
            and autopaste_value is True
            and bool(no_target_log)
            and not os.path.exists(autopaste_path),
            f"value={autopaste_value} error={autopaste_error} "
            f"log={bool(no_target_log)} spool_exists={os.path.exists(autopaste_path)}",
        )

        # Keep the existing M0 writeback/self-loop suite deterministic by
        # disabling auto-paste for those calls (manual Ctrl+V behavior).
        subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "set",
                "org.gnome.shell.extensions.clip-kit",
                "auto-paste",
                "false",
            ],
            env=env,
            check=True,
        )

        # Find Xwayland display/auth for xsel clipboard fixture.
        display_match = wait_for(
            lambda: re.search(
                r"Using public X11 display :(\d+)", read_text(shell_log_path)
            ),
            timeout=10,
            interval=0.1,
        )
        auth_path = wait_for(
            lambda: next(
                (
                    os.path.join(env["XDG_RUNTIME_DIR"], name)
                    for name in os.listdir(env["XDG_RUNTIME_DIR"])
                    if name.startswith(".mutter-Xwaylandauth")
                ),
                None,
            ),
            timeout=10,
            interval=0.1,
        )
        display = f":{display_match.group(1)}" if display_match else ""
        record("xwayland_fixture_ready", bool(display and auth_path), f"display={display} auth={bool(auth_path)}")

        # Launch the GPUI probe window with the production app_id.
        probe_bin = os.path.join(REPO_ROOT, "target", "debug", "examples", "probe_window")
        probe_env = env.copy()
        probe = subprocess.Popen(
            [probe_bin],
            env=probe_env,
            stdout=probe_log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(probe)
        probe_ready = wait_for(
            lambda: "[probe] window opened" in read_text(probe_log_path),
            timeout=15,
        )
        record("gpui_probe_window_opened", probe_ready, probe_log_path)

        # Open a second window so activation can move focus to the probe window.
        zenity = subprocess.Popen(
            ["zenity", "--info", "--text=focus test", "--title=focus-test"],
            env=env,
            stdout=zenity_log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(zenity)
        time.sleep(1.0)

        test_env = env.copy()
        test_env["CLIPKIT_TEST_ISOLATED_BUS"] = "1"
        test_env["CLIPKIT_TEST_X11_DISPLAY"] = display
        test_env["CLIPKIT_TEST_X11_AUTHORITY"] = auth_path or ""
        run = subprocess.run(
            [
                "cargo",
                "test",
                "--locked",
                "--test",
                "gnome_bridge",
                "--",
                "--ignored",
                "--test-threads=1",
            ],
            cwd=REPO_ROOT,
            env=test_env,
            capture_output=True,
            text=True,
            timeout=180,
        )
        print(run.stdout, end="", flush=True)
        if run.stderr:
            print(run.stderr, end="", flush=True)
        record("rust_bridge_integration_test", run.returncode == 0, f"exit={run.returncode}")

        time.sleep(0.4)
        shell_text = read_text(shell_log_path)
        activation_lines = re.findall(
            r"\[clip-kit\] panel activated app_id=org\.clipkit\.ClipKit .*",
            shell_text,
        )
        activation_ok = []
        for line in activation_lines:
            match = re.search(
                r"center_requested=true moved=true target=(-?\d+),(-?\d+) after=(-?\d+),(-?\d+)",
                line,
            )
            activation_ok.append(
                bool(
                    match
                    and match.group(1) == match.group(3)
                    and match.group(2) == match.group(4)
                )
            )
        moved_ok = bool(activation_lines) and len(activation_lines) >= 2 and all(activation_ok)
        record(
            "extension_activate_and_center_logged",
            moved_ok,
            f"activations={len(activation_lines)} ok={activation_ok} last={activation_lines[-1] if activation_lines else 'missing'}",
        )
        record(
            "spool_dir_empty",
            not os.listdir(os.path.join(env["XDG_RUNTIME_DIR"], "clip-kit", "spool"))
            if os.path.isdir(os.path.join(env["XDG_RUNTIME_DIR"], "clip-kit", "spool"))
            else True,
            "spool clean",
        )

        # Disabling the extension while SetClipboard is in flight must reply promptly
        # with false, cancel async IO, and remove the spool file (IMP-008).
        conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        os.makedirs(spool_dir, mode=0o700, exist_ok=True)
        inflight_path = os.path.join(spool_dir, "s-900-abcdef0123456789.bin")
        payload_size = 16 * 1024 * 1024
        with open(inflight_path, "wb") as handle:
            handle.write(b"\0" * payload_size)
        os.chmod(inflight_path, 0o600)
        inflight_state = {"called": False, "value": None, "error": None}

        def on_set_reply(connection, res, *_args):
            try:
                reply = connection.call_finish(res)
                inflight_state["value"] = bool(reply.unpack()[0])
            except Exception as exc:  # noqa: BLE001
                inflight_state["error"] = str(exc)
            inflight_state["called"] = True

        conn.call(
            EXT_BUS_NAME,
            "/org/clipkit/ClipKit/Extension",
            "org.clipkit.ClipKit.Extension",
            "SetClipboard",
            GLib.Variant("(stst)", ("image/png", payload_size, inflight_path, 0)),
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            5000,
            None,
            on_set_reply,
        )
        disabled_inflight = conn.call_sync(
            "org.gnome.Shell.Extensions",
            "/org/gnome/Shell/Extensions",
            "org.gnome.Shell.Extensions",
            "DisableExtension",
            GLib.Variant("(s)", (EXT_UUID,)),
            None,
            Gio.DBusCallFlags.NONE,
            5000,
            None,
        ).unpack()[0]
        ctx = GLib.MainContext.default()
        deadline = time.time() + 3.0
        while time.time() < deadline and not inflight_state["called"]:
            while ctx.pending():
                ctx.iteration(False)
            time.sleep(0.02)
        cancelled_promptly = (
            inflight_state["called"]
            and inflight_state["value"] is False
            and inflight_state["error"] is None
        )
        record(
            "disable_cancels_inflight_setclipboard",
            bool(disabled_inflight)
            and cancelled_promptly
            and not os.path.exists(inflight_path),
            f"disabled={disabled_inflight} called={inflight_state['called']} "
            f"value={inflight_state['value']} error={inflight_state['error']} "
            f"spool_exists={os.path.exists(inflight_path)}",
        )
        inflight_name = os.path.basename(inflight_path)

        def shell_fds_for(basename):
            fd_dir = f"/proc/{shell.pid}/fd"
            try:
                names = os.listdir(fd_dir)
            except OSError:
                return None
            found = []
            for name in names:
                try:
                    target = os.readlink(os.path.join(fd_dir, name))
                except OSError:
                    continue
                if basename in target:
                    found.append(name)
            return found

        fds_closed = wait_for(
            lambda: shell_fds_for(inflight_name) == [],
            timeout=2.0,
            interval=0.05,
        )
        record(
            "disable_cancels_inflight_closes_fd",
            bool(fds_closed),
            f"fds={shell_fds_for(inflight_name)}",
        )
        enabled_again = conn.call_sync(
            "org.gnome.Shell.Extensions",
            "/org/gnome/Shell/Extensions",
            "org.gnome.Shell.Extensions",
            "EnableExtension",
            GLib.Variant("(s)", (EXT_UUID,)),
            None,
            Gio.DBusCallFlags.NONE,
            5000,
            None,
        ).unpack()[0]
        reenabled = wait_for(lambda: bus_has_name(EXT_BUS_NAME), timeout=10)
        record(
            "extension_reenabled_after_inflight_disable",
            bool(enabled_again) and bool(reenabled),
            "extension back online",
        )

        # Extension-side SetClipboard must read spool bytes via O_NOFOLLOW fd and
        # reject a symlink replacement without touching the clipboard (IMP-007).
        xsel_env = env.copy()
        xsel_env["DISPLAY"] = display
        xsel_env["XAUTHORITY"] = auth_path or ""

        def read_clipboard():
            result = subprocess.run(
                ["xsel", "--clipboard", "--output"],
                env=xsel_env,
                capture_output=True,
                text=True,
                timeout=5,
            )
            return result.stdout if result.returncode == 0 else ""

        normal_payload = "SETCLIPBOARD_MARKER_CLIPKIT 中文"
        normal_bytes = normal_payload.encode("utf-8")
        normal_path = os.path.join(spool_dir, "s-901-abcdef0123456789.bin")
        with open(normal_path, "wb") as handle:
            handle.write(normal_bytes)
        os.chmod(normal_path, 0o600)
        try:
            normal_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    ("text/plain;charset=utf-8", len(normal_bytes), normal_path, 77),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            normal_error = None
        except Exception as exc:  # noqa: BLE001
            normal_value = None
            normal_error = str(exc)
        clipboard_set = bool(
            wait_for(lambda: read_clipboard() == normal_payload, timeout=5, interval=0.1)
        )
        record(
            "extension_setclipboard_spool_success",
            normal_error is None
            and normal_value is True
            and clipboard_set
            and not os.path.exists(normal_path),
            f"value={normal_value} error={normal_error} clipboard_set={clipboard_set} "
            f"spool_exists={os.path.exists(normal_path)}",
        )

        outside_path = os.path.join(TMP, "outside-spool-marker.txt")
        outside_payload = "SHOULD_NOT_READ_SPOOL_SYMLINK"
        outside_bytes = outside_payload.encode("utf-8")
        with open(outside_path, "wb") as handle:
            handle.write(outside_bytes)
        os.chmod(outside_path, 0o600)
        symlink_path = os.path.join(spool_dir, "s-902-abcdef012345678a.bin")
        os.symlink(outside_path, symlink_path)
        try:
            symlink_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    ("text/plain;charset=utf-8", len(outside_bytes), symlink_path, 78),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            symlink_error = None
        except Exception as exc:  # noqa: BLE001
            symlink_value = None
            symlink_error = str(exc)
        clipboard_unchanged = read_clipboard() == normal_payload
        record(
            "extension_setclipboard_rejects_spool_symlink",
            symlink_error is None
            and symlink_value is False
            and clipboard_unchanged
            and not os.path.lexists(symlink_path)
            and os.path.exists(outside_path),
            f"value={symlink_value} error={symlink_error} "
            f"clipboard_unchanged={clipboard_unchanged} "
            f"symlink_exists={os.path.lexists(symlink_path)}",
        )

        # Auto-paste with an unparsable shortcut must log invalid_shortcut and
        # never inject. Settings are written into the isolated dconf only.
        zenity2 = subprocess.Popen(
            ["zenity", "--info", "--text=autopaste target", "--title=autopaste-target"],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        procs.append(zenity2)
        time.sleep(1.0)
        try:
            zenity_activated = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "ActivatePanel",
                GLib.Variant("(sb)", ("zenity", False)),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
        except Exception:  # noqa: BLE001
            zenity_activated = None
        time.sleep(0.6)
        subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "set",
                "org.gnome.shell.extensions.clip-kit",
                "auto-paste",
                "true",
            ],
            env=env,
            check=True,
        )
        subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "set",
                "org.gnome.shell.extensions.clip-kit",
                "default-paste-keybinding",
                "not-a-valid-shortcut",
            ],
            env=env,
            check=True,
        )
        invalid_path = os.path.join(spool_dir, "s-903-abcdef0123456789.bin")
        invalid_payload = "AUTOPASTE_INVALID_SHORTCUT_MARKER"
        invalid_bytes = invalid_payload.encode("utf-8")
        with open(invalid_path, "wb") as handle:
            handle.write(invalid_bytes)
        os.chmod(invalid_path, 0o600)
        try:
            invalid_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    ("text/plain;charset=utf-8", len(invalid_bytes), invalid_path, 903),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            invalid_error = None
        except Exception as exc:  # noqa: BLE001
            invalid_value = None
            invalid_error = str(exc)
        invalid_any_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] auto_paste write_id=903 .*",
                read_text(shell_log_path),
            ),
            timeout=3,
            interval=0.1,
        )
        invalid_line = invalid_any_log.group(0) if invalid_any_log else ""
        invalid_log = (
            "ok=false reason=invalid_shortcut" in invalid_line
            and "ok=true" not in invalid_line
        )
        record(
            "autopaste_invalid_shortcut_skips",
            invalid_error is None
            and invalid_value is True
            and invalid_log
            and not os.path.exists(invalid_path),
            f"value={invalid_value} error={invalid_error} "
            f"line={invalid_line!r} activated={zenity_activated} "
            f"spool_exists={os.path.exists(invalid_path)}",
        )
        subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "set",
                "org.gnome.shell.extensions.clip-kit",
                "default-paste-keybinding",
                "<Control>v",
            ],
            env=env,
            check=True,
        )
        # Disabling the extension while auto-paste is pending must cancel
        # without injecting keys.
        pending_path = os.path.join(spool_dir, "s-904-abcdef0123456789.bin")
        pending_payload = b"AUTOPASTE_DISABLE_PENDING_MARKER"
        with open(pending_path, "wb") as handle:
            handle.write(pending_payload)
        os.chmod(pending_path, 0o600)
        try:
            pending_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    (
                        "text/plain;charset=utf-8",
                        len(pending_payload),
                        pending_path,
                        904,
                    ),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            pending_error = None
        except Exception as exc:  # noqa: BLE001
            pending_value = None
            pending_error = str(exc)
        disabled_pending = conn.call_sync(
            "org.gnome.Shell.Extensions",
            "/org/gnome/Shell/Extensions",
            "org.gnome.Shell.Extensions",
            "DisableExtension",
            GLib.Variant("(s)", (EXT_UUID,)),
            None,
            Gio.DBusCallFlags.NONE,
            5000,
            None,
        ).unpack()[0]
        pending_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] auto_paste write_id=904 ok=false reason=disabled",
                read_text(shell_log_path),
            ),
            timeout=3,
            interval=0.1,
        )
        pending_injected = re.search(
            r"\[clip-kit\] auto_paste write_id=904 ok=true",
            read_text(shell_log_path),
        )
        enabled_pending_again = conn.call_sync(
            "org.gnome.Shell.Extensions",
            "/org/gnome/Shell/Extensions",
            "org.gnome.Shell.Extensions",
            "EnableExtension",
            GLib.Variant("(s)", (EXT_UUID,)),
            None,
            Gio.DBusCallFlags.NONE,
            5000,
            None,
        ).unpack()[0]
        pending_reenabled = wait_for(lambda: bus_has_name(EXT_BUS_NAME), timeout=10)
        record(
            "autopaste_disable_cancels_pending",
            pending_error is None
            and pending_value is True
            and bool(disabled_pending)
            and bool(pending_log)
            and not pending_injected
            and bool(enabled_pending_again)
            and bool(pending_reenabled),
            f"value={pending_value} error={pending_error} "
            f"disabled={disabled_pending} log={bool(pending_log)} "
            f"injected={bool(pending_injected)} reenabled={bool(pending_reenabled)}",
        )
        conn.call_sync(
            EXT_BUS_NAME,
            "/org/clipkit/ClipKit/Extension",
            "org.clipkit.ClipKit.Extension",
            "ActivatePanel",
            GLib.Variant("(sb)", ("zenity", False)),
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            5000,
            None,
        )
        time.sleep(0.5)
        # An external clipboard write while auto-paste is pending must cancel
        # with clipboard_changed and never inject.
        changed_path = os.path.join(spool_dir, "s-905-abcdef0123456789.bin")
        changed_payload = b"AUTOPASTE_CLIPBOARD_CHANGED_MARKER"
        with open(changed_path, "wb") as handle:
            handle.write(changed_payload)
        os.chmod(changed_path, 0o600)
        try:
            changed_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    (
                        "text/plain;charset=utf-8",
                        len(changed_payload),
                        changed_path,
                        905,
                    ),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            changed_error = None
        except Exception as exc:  # noqa: BLE001
            changed_value = None
            changed_error = str(exc)
        time.sleep(0.04)
        try:
            subprocess.run(
                ["xsel", "--clipboard", "--input"],
                env=xsel_env,
                input="EXTERNAL_CLIPBOARD_MARKER",
                text=True,
                timeout=3,
                capture_output=True,
            )
        except Exception:  # noqa: BLE001
            pass
        changed_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] auto_paste write_id=905 ok=false reason=clipboard_changed",
                read_text(shell_log_path),
            ),
            timeout=3,
            interval=0.05,
        )
        changed_injected = re.search(
            r"\[clip-kit\] auto_paste write_id=905 ok=true",
            read_text(shell_log_path),
        )
        record(
            "autopaste_clipboard_changed_skips",
            changed_error is None
            and changed_value is True
            and bool(changed_log)
            and not changed_injected,
            f"value={changed_value} error={changed_error} "
            f"log={bool(changed_log)} injected={bool(changed_injected)}",
        )
        # Opening the panel while auto-paste is pending must cancel with
        # panel_opened and never inject.
        conn.call_sync(
            EXT_BUS_NAME,
            "/org/clipkit/ClipKit/Extension",
            "org.clipkit.ClipKit.Extension",
            "ActivatePanel",
            GLib.Variant("(sb)", ("zenity", False)),
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            5000,
            None,
        )
        time.sleep(0.5)
        mismatch_path = os.path.join(spool_dir, "s-906-abcdef0123456789.bin")
        mismatch_payload = b"AUTOPASTE_PANEL_OPENED_MARKER"
        with open(mismatch_path, "wb") as handle:
            handle.write(mismatch_payload)
        os.chmod(mismatch_path, 0o600)
        try:
            mismatch_value = conn.call_sync(
                EXT_BUS_NAME,
                "/org/clipkit/ClipKit/Extension",
                "org.clipkit.ClipKit.Extension",
                "SetClipboard",
                GLib.Variant(
                    "(stst)",
                    (
                        "text/plain;charset=utf-8",
                        len(mismatch_payload),
                        mismatch_path,
                        906,
                    ),
                ),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                5000,
                None,
            ).unpack()[0]
            mismatch_error = None
        except Exception as exc:  # noqa: BLE001
            mismatch_value = None
            mismatch_error = str(exc)
        time.sleep(0.06)
        conn.call_sync(
            EXT_BUS_NAME,
            "/org/clipkit/ClipKit/Extension",
            "org.clipkit.ClipKit.Extension",
            "ActivatePanel",
            GLib.Variant("(sb)", ("org.clipkit.ClipKit", False)),
            None,
            Gio.DBusCallFlags.NO_AUTO_START,
            5000,
            None,
        )
        mismatch_log = wait_for(
            lambda: re.search(
                r"\[clip-kit\] auto_paste write_id=906 ok=false reason=panel_opened",
                read_text(shell_log_path),
            ),
            timeout=3,
            interval=0.05,
        )
        mismatch_injected = re.search(
            r"\[clip-kit\] auto_paste write_id=906 ok=true",
            read_text(shell_log_path),
        )
        record(
            "autopaste_panel_opened_cancels_pending",
            mismatch_error is None
            and mismatch_value is True
            and bool(mismatch_log)
            and not mismatch_injected,
            f"value={mismatch_value} error={mismatch_error} "
            f"log={bool(mismatch_log)} injected={bool(mismatch_injected)}",
        )
        subprocess.run(
            [
                "gsettings",
                "--schemadir",
                schema_dir,
                "set",
                "org.gnome.shell.extensions.clip-kit",
                "auto-paste",
                "false",
            ],
            env=env,
            check=True,
        )
        try:
            os.killpg(zenity2.pid, signal.SIGTERM)
            zenity2.wait(timeout=2)
        except Exception:
            pass

        # Production binary CLI contract (no service running yet).
        binary = os.path.join(REPO_ROOT, "target", "debug", "clip-kit")
        bin_env = env.copy()
        bin_env["RUST_LOG"] = "info"
        version_run = subprocess.run(
            [binary, "--version"], env=bin_env, capture_output=True, text=True, timeout=10
        )
        record(
            "cli_version",
            version_run.returncode == 0
            and version_run.stdout.startswith("clip-kit ")
            and version_run.stderr == "",
            f"exit={version_run.returncode} out={version_run.stdout.strip()}",
        )
        help_run = subprocess.run(
            [binary, "--help"], env=bin_env, capture_output=True, text=True, timeout=10
        )
        record(
            "cli_help",
            help_run.returncode == 0
            and "USAGE:" in help_run.stdout
            and "toggle" in help_run.stdout,
            f"exit={help_run.returncode}",
        )
        bogus_run = subprocess.run(
            [binary, "bogus"], env=bin_env, capture_output=True, text=True, timeout=10
        )
        record(
            "cli_unknown_argument_exit_2",
            bogus_run.returncode == 2
            and "unknown argument: bogus" in bogus_run.stderr
            and "USAGE:" in bogus_run.stderr,
            f"exit={bogus_run.returncode} stderr={bogus_run.stderr.strip()[:120]}",
        )
        toggle_missing = subprocess.run(
            [binary, "toggle"], env=bin_env, capture_output=True, text=True, timeout=10
        )
        record(
            "cli_toggle_without_service_fails",
            toggle_missing.returncode != 0
            and "service is not available" in toggle_missing.stderr
            and not bus_has_name("org.clipkit.ClipKit"),
            f"exit={toggle_missing.returncode} stderr={toggle_missing.stderr.strip()[:160]}",
        )

        # Production binary smoke test: start service, CLI toggle, single instance, SIGTERM shutdown.
        service_log = open(service_log_path, "wb")
        service = subprocess.Popen(
            [binary],
            env=bin_env,
            stdout=service_log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(service)
        service_ready = wait_for(lambda: bus_has_name("org.clipkit.ClipKit"), timeout=10)
        record("app_binary_service_started", service_ready, service_log_path)
        toggle_run = subprocess.run(
            [binary, "toggle"], env=bin_env, capture_output=True, text=True, timeout=10
        )
        record(
            "cli_toggle_running_service",
            service_ready and toggle_run.returncode == 0,
            f"exit={toggle_run.returncode} stderr={toggle_run.stderr.strip()[:120]}",
        )
        second_run = subprocess.run(
            [binary], env=bin_env, capture_output=True, text=True, timeout=10
        )
        second_output = second_run.stdout + second_run.stderr
        record(
            "second_instance_exits_zero",
            second_run.returncode == 0
            and bool(re.search(r"already[ _]running", second_output)),
            f"exit={second_run.returncode} out={second_output.strip()[:160]}",
        )
        if service.poll() is None:
            try:
                os.killpg(service.pid, signal.SIGTERM)
            except Exception:
                pass
            try:
                service.wait(timeout=5)
                graceful = service.returncode == 0
            except subprocess.TimeoutExpired:
                graceful = False
            record("service_sigterm_graceful", graceful, f"exit={service.returncode}")
        else:
            record("service_sigterm_graceful", False, "service exited early")
        service_log.flush()

        final_shell_text = read_text(shell_log_path)
        final_activation_lines = re.findall(
            r"\[clip-kit\] panel activated app_id=org\.clipkit\.ClipKit center_requested=true .*",
            final_shell_text,
        )
        final_activation_ok = []
        for line in final_activation_lines:
            match = re.search(
                r"center_requested=true moved=true target=(-?\d+),(-?\d+) after=(-?\d+),(-?\d+)",
                line,
            )
            final_activation_ok.append(
                bool(
                    match
                    and match.group(1) == match.group(3)
                    and match.group(2) == match.group(4)
                )
            )
        record(
            "extension_activate_and_center_binary_open",
            len(final_activation_lines) >= 3 and all(final_activation_ok),
            f"activations={len(final_activation_lines)} ok={final_activation_ok} last={final_activation_lines[-1] if final_activation_lines else 'missing'}",
        )
        all_logs = "\n".join(
            [
                final_shell_text,
                read_text(probe_log_path),
                read_text(os.path.join(TMP, "zenity.log")),
                run.stdout,
                run.stderr,
                read_text(service_log_path),
                toggle_run.stdout,
                toggle_run.stderr,
                second_run.stdout,
                second_run.stderr,
                version_run.stdout,
                version_run.stderr,
                help_run.stdout,
                help_run.stderr,
                bogus_run.stdout,
                bogus_run.stderr,
                toggle_missing.stdout,
                toggle_missing.stderr,
            ]
        )
        record(
            "no_content_in_logs",
            "SECRET_MARKER_CLIPKIT" not in all_logs
            and "AUTOPASTE_NO_TARGET_MARKER" not in all_logs
            and "AUTOPASTE_INVALID_SHORTCUT_MARKER" not in all_logs
            and "AUTOPASTE_DISABLE_PENDING_MARKER" not in all_logs
            and "AUTOPASTE_CLIPBOARD_CHANGED_MARKER" not in all_logs
            and "AUTOPASTE_PANEL_OPENED_MARKER" not in all_logs,
            "marker text absent from shell/probe/zenity/test/service logs",
        )
        js_errors = [
            line
            for line in final_shell_text.splitlines()
            if any(token in line for token in ("JS ERROR", "Gjs-CRITICAL", "Gjs-WARNING", "Unhandled exception"))
        ]
        record("shell_log_no_js_errors", not js_errors, js_errors[-5:] if js_errors else "clean")

        clip_lines = [line for line in final_shell_text.splitlines() if "[clip-kit]" in line]
        print("--- shell log [clip-kit] lines ---", flush=True)
        for line in clip_lines[-20:]:
            print(line, flush=True)
    finally:
        try:
            clear_env = env.copy()
            display_match = re.search(
                r"Using public X11 display :(\d+)", read_text(shell_log_path)
            )
            auth_path = next(
                (
                    os.path.join(env["XDG_RUNTIME_DIR"], name)
                    for name in os.listdir(env["XDG_RUNTIME_DIR"])
                    if name.startswith(".mutter-Xwaylandauth")
                ),
                None,
            )
            if display_match and auth_path:
                clear_env["DISPLAY"] = f":{display_match.group(1)}"
                clear_env["XAUTHORITY"] = auth_path
                subprocess.run(
                    ["xsel", "--clipboard", "--clear"],
                    env=clear_env,
                    timeout=2,
                    capture_output=True,
                )
        except Exception:
            pass
        for proc in reversed(procs):
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except Exception:
                pass
        time.sleep(0.8)
        for proc in reversed(procs):
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except Exception:
                pass
        if service_log is not None:
            service_log.close()
        shell_log.close()
        probe_log.close()
        zenity_log.close()
        failed = [item for item in results if not item["ok"]]
        print("--- summary ---", flush=True)
        print(json.dumps({"ok": not failed, "results": results}, ensure_ascii=False, indent=2), flush=True)
        if failed:
            sys.exit(1)


if __name__ == "__main__":
    main()