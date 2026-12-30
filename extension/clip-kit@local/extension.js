// clip-kit GNOME Shell companion extension.
//
// Thin system integration only:
//   - captures clipboard text/images via Meta.Selection + St.Clipboard and forwards them to
//     the clip-kit app over session D-Bus (payload bytes via a private spool file);
//   - writes clipboard content requested by the app via St.Clipboard.set_content;
//   - registers the toggle-panel global shortcut and asks the app to toggle;
//   - activates and optionally centers the GPUI panel window on the focused monitor.
//
// Production code never invokes wl-copy/wl-paste and never logs clipboard content.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GioUnix from 'gi://GioUnix';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {PACKAGE_VERSION} from 'resource:///org/gnome/shell/misc/config.js';

import {
    buildKeySequence,
    normalizeAccelerator,
    resolvePasteAccelerator,
    validatePasteBindings,
} from './autopaste.js';

const APP_BUS_NAME = 'org.clipkit.ClipKit';
const APP_OBJECT_PATH = '/org/clipkit/ClipKit';
const APP_INTERFACE = 'org.clipkit.ClipKit';

const APP_ID = 'org.clipkit.ClipKit';

const EXT_BUS_NAME = 'org.clipkit.ClipKit.Extension';
const EXT_OBJECT_PATH = '/org/clipkit/ClipKit/Extension';
const EXT_INTERFACE = 'org.clipkit.ClipKit.Extension';

const PROTOCOL_VERSION = 2;
const EXTENSION_UUID = 'clip-kit@local';

const MAX_TEXT_BYTES = 1_000_000;
const MAX_IMAGE_BYTES = 30_000_000;
const SELF_WRITE_WINDOW_MS = 3000;
const TOGGLE_TIMEOUT_MS = 2000;
const CAPTURE_CALL_TIMEOUT_MS = 5000;
const KEYBINDING_NAME = 'toggle-panel';
const AUTO_PASTE_START_DELAY_MS = 30;
const AUTO_PASTE_FOCUS_TIMEOUT_MS = 300;
const AUTO_PASTE_STABILIZE_MS = 120;

// Linux generic open(2) flags; GJS does not expose the O_* constants.
const LINUX_O_RDONLY = 0;
const LINUX_O_NONBLOCK = 0o4000;
const LINUX_O_NOFOLLOW = 0o400000;
const LINUX_O_CLOEXEC = 0o2000000;

const IMAGE_MIMES = ['image/png', 'image/jpeg'];
const CLIPBOARD_MIME_CANDIDATES = [
    'text/plain;charset=utf-8',
    'UTF8_STRING',
    'text/plain',
];
const PASSWORD_HINT_MIMES = ['x-kde-passwordManagerHint'];

const IFACE_XML = `<node>
  <interface name="${EXT_INTERFACE}">
    <method name="SetClipboard">
      <arg type="s" direction="in"/>
      <arg type="t" direction="in"/>
      <arg type="s" direction="in"/>
      <arg type="t" direction="in"/>
      <arg type="b" direction="out"/>
    </method>
    <method name="ActivatePanel">
      <arg type="s" direction="in"/>
      <arg type="b" direction="in"/>
      <arg type="b" direction="out"/>
    </method>
    <method name="GetInfo">
      <arg type="s" direction="out"/>
    </method>
    <method name="GetAutoPasteConfig">
      <arg type="s" direction="out"/>
    </method>
    <method name="SetAutoPasteConfig">
      <arg type="b" direction="in"/>
      <arg type="s" direction="in"/>
      <arg type="as" direction="in"/>
      <arg type="s" direction="out"/>
    </method>
  </interface>
</node>`;

export default class ClipKitExtension extends Extension {
    enable() {
        this._enabled = true;
        this._selection = null;
        this._ownerChangedId = 0;
        this._focusSignalId = 0;
        this._lastFocusMonitor = null;
        this._captureGen = 0;
        this._spoolCounter = 0;
        this._cachedUid = undefined;
        this._settings = null;
        this._keybindingRegistered = false;
        this._pendingWrite = null;
        this._lastFocusTarget = null;
        this._pendingPaste = null;
        this._pasteGeneration = 0;
        this._virtualKeyboard = null;
        this._indicator = null;
        this._spoolCancellable = new Gio.Cancellable();
        this._requests = new Set();
        this._activateRequests = new Set();
        this._captureFailLogged = false;
        this._dbusConn = Gio.DBus.session;
        this._ownerId = 0;
        this._registrationId = 0;

        this._cleanupStaleSpool();
        this._setupKeybinding();
        this._setupSelection();
        this._setupFocusTracking();
        this._setupDbus();
        this._setupIndicator();
        let allowed = 'unknown';
        try {
            allowed = Main.wm._allowedKeybindings?.[KEYBINDING_NAME] ?? 'missing';
        } catch (_e) {
            allowed = 'error';
        }
        console.log(`[clip-kit] extension enabled keybinding=${this._keybindingRegistered} allowed=${allowed}`);
    }

    disable() {
        this._enabled = false;
        this._captureGen++;
        this._pendingWrite = null;
        this._cancelAutoPaste('disabled');
        this._pendingPaste = null;
        this._virtualKeyboard = null;
        this._lastFocusTarget = null;
        if (this._requests) {
            for (const request of [...this._requests]) {
                if (request.done)
                    continue;
                request.done = true;
                this._closeRequestStream(request);
                if (request.timerId) {
                    try {
                        GLib.source_remove(request.timerId);
                    } catch (_e) {
                    }
                    request.timerId = 0;
                }
                try {
                    request.cancellable.cancel();
                } catch (_e) {
                }
                if (request.path)
                    this._removeFile(request.path);
                this._reply(request.invocation, new GLib.Variant('(b)', [false]));
            }
            this._requests.clear();
        }
        if (this._activateRequests) {
            for (const request of [...this._activateRequests])
                this._finishActivate(request, false);
            this._activateRequests.clear();
        }
        if (this._spoolCancellable) {
            try {
                this._spoolCancellable.cancel();
            } catch (_e) {
            }
            this._spoolCancellable = null;
        }
        if (this._selection && this._ownerChangedId) {
            try {
                this._selection.disconnect(this._ownerChangedId);
            } catch (_e) {
            }
        }
        this._selection = null;
        this._ownerChangedId = 0;
        if (this._focusSignalId) {
            try {
                global.display.disconnect(this._focusSignalId);
            } catch (_e) {
            }
        }
        this._focusSignalId = 0;
        this._lastFocusMonitor = null;
        try {
            if (this._keybindingRegistered)
                Main.wm.removeKeybinding(KEYBINDING_NAME);
        } catch (e) {
            console.debug(`[clip-kit] removeKeybinding failed: ${String(e.code ?? 'error')}`);
        }
        this._keybindingRegistered = false;
        if (this._indicator) {
            try {
                this._indicator.destroy();
            } catch (_e) {
            }
            this._indicator = null;
        }
        try {
            if (this._registrationId)
                this._dbusConn.unregister_object(this._registrationId);
        } catch (_e) {
        }
        this._registrationId = 0;
        if (this._ownerId) {
            try {
                Gio.bus_unown_name(this._ownerId);
            } catch (_e) {
            }
        }
        this._ownerId = 0;
        console.log('[clip-kit] extension disabled');
    }

    _setupKeybinding() {
        try {
            this._settings = this.getSettings();
            Main.wm.addKeybinding(
                KEYBINDING_NAME,
                this._settings,
                Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW,
                () => this._callAppToggle(),
            );
            this._keybindingRegistered = true;
        } catch (e) {
            console.debug(`[clip-kit] addKeybinding failed: ${String(e.code ?? 'error')}`);
        }
    }

    _setupIndicator() {
        try {
            const iconPath = GLib.build_filenamev([
                this.path,
                'icons',
                'clip-kit-symbolic.svg',
            ]);
            let icon;
            if (GLib.file_test(iconPath, GLib.FileTest.EXISTS)) {
                icon = new St.Icon({
                    gicon: Gio.FileIcon.new(Gio.File.new_for_path(iconPath)),
                    style_class: 'system-status-icon',
                    icon_size: 16,
                });
            } else {
                icon = new St.Icon({
                    icon_name: 'edit-paste-symbolic',
                    style_class: 'system-status-icon',
                });
            }
            const indicator = new PanelMenu.Button(0.0, 'clip-kit', true);
            indicator.add_child(icon);
            indicator.set_accessible_name('clip-kit 剪贴板历史');
            indicator.connect('button-press-event', (_actor, event) => {
                try {
                    if (event.get_button() === Clutter.BUTTON_PRIMARY) {
                        this._callAppToggle();
                        return Clutter.EVENT_STOP;
                    }
                } catch (e) {
                    console.debug(`[clip-kit] indicator click failed: ${String(e.code ?? 'error')}`);
                }
                return Clutter.EVENT_PROPAGATE;
            });
            const existing = Main.panel.statusArea?.[EXTENSION_UUID];
            if (existing && existing !== indicator)
                existing.destroy();
            Main.panel.addToStatusArea(EXTENSION_UUID, indicator, 0, 'right');
            this._indicator = indicator;
            console.log('[clip-kit] tray indicator ready');
        } catch (e) {
            console.debug(`[clip-kit] tray indicator failed: ${String(e.code ?? 'error')}`);
        }
    }

    _setupSelection() {
        try {
            this._selection = global.display.get_selection();
            this._ownerChangedId = this._selection.connect(
                'owner-changed',
                (_selection, selectionType) => {
                    try {
                        if (selectionType !== Meta.SelectionType.SELECTION_CLIPBOARD)
                            return;
                        this._onClipboardChanged();
                    } catch (e) {
                        console.debug(`[clip-kit] clipboard handler failed: ${String(e.code ?? 'error')}`);
                    }
                },
            );
        } catch (e) {
            console.debug(`[clip-kit] selection listener failed: ${String(e.code ?? 'error')}`);
        }
    }

    _setupFocusTracking() {
        try {
            this._focusSignalId = global.display.connect('notify::focus-window', () => {
                try {
                    this._updateFocusMonitor();
                    this._updateFocusTarget();
                    this._onPendingFocusChanged();
                } catch (_e) {
                }
            });
            this._updateFocusMonitor();
            this._updateFocusTarget();
        } catch (e) {
            console.debug(`[clip-kit] focus tracking failed: ${String(e.code ?? 'error')}`);
            this._focusSignalId = 0;
        }
    }

    _updateFocusMonitor() {
        try {
            const win = global.display.focus_window;
            if (!win)
                return;
            let wmClass = null;
            try {
                wmClass = win.get_wm_class?.() ?? null;
            } catch (_e) {
                wmClass = null;
            }
            if (wmClass === APP_ID)
                return;
            const index = win.get_monitor?.();
            if (typeof index === 'number' && index >= 0)
                this._lastFocusMonitor = index;
        } catch (_e) {
        }
    }

    _wmClassOf(win) {
        try {
            const value = win?.get_wm_class?.();
            return typeof value === 'string' ? value : '';
        } catch (_e) {
            return '';
        }
    }

    _wmInstanceOf(win) {
        try {
            const value = win?.get_wm_class_instance?.();
            return typeof value === 'string' ? value : '';
        } catch (_e) {
            return '';
        }
    }

    _windowId(win) {
        try {
            if (typeof win?.get_id === 'function') {
                const id = win.get_id();
                if (typeof id === 'number' && Number.isFinite(id))
                    return id;
            }
        } catch (_e) {
        }
        try {
            if (typeof win?.id === 'number' && Number.isFinite(win.id))
                return win.id;
        } catch (_e) {
        }
        return null;
    }

    _isPanelWindow(win) {
        if (!win)
            return false;
        return this._wmClassOf(win) === APP_ID || this._wmInstanceOf(win) === APP_ID;
    }

    _isTrackableWindow(win) {
        if (!win || this._isPanelWindow(win))
            return false;
        try {
            const type = win.get_window_type?.();
            if (typeof type === 'number') {
                const allowed = [
                    Meta.WindowType.NORMAL,
                    Meta.WindowType.DIALOG,
                    Meta.WindowType.MODAL_DIALOG,
                    Meta.WindowType.UTILITY,
                ].filter(value => typeof value === 'number');
                if (allowed.length > 0 && !allowed.includes(type))
                    return false;
            }
        } catch (_e) {
        }
        return true;
    }

    _makeFocusTarget(win) {
        return {
            win,
            id: this._windowId(win),
            wmClass: this._wmClassOf(win),
            wmInstance: this._wmInstanceOf(win),
        };
    }

    _updateFocusTarget() {
        try {
            const win = global.display.focus_window;
            if (!this._isTrackableWindow(win))
                return;
            this._lastFocusTarget = this._makeFocusTarget(win);
        } catch (_e) {
        }
    }

    _sameWindow(a, b) {
        if (!a || !b)
            return false;
        if (a === b)
            return true;
        const idA = this._windowId(a);
        const idB = this._windowId(b);
        return idA !== null && idB !== null && idA === idB;
    }

    _findLiveTargetWindow(target) {
        if (!target)
            return null;
        let actors = [];
        try {
            actors = global.get_window_actors();
        } catch (_e) {
            return null;
        }
        for (const actor of actors) {
            let win = null;
            try {
                win = actor.meta_window ?? actor.get_meta_window?.();
            } catch (_e) {
                continue;
            }
            if (!win)
                continue;
            let matches = win === target.win
                || (target.id !== null && target.id !== undefined
                    && this._windowId(win) === target.id);
            if (!matches)
                continue;
            if (this._isPanelWindow(win))
                continue;
            if (target.wmClass) {
                const currentClass = this._wmClassOf(win);
                if (currentClass && currentClass.toLowerCase() !== target.wmClass.toLowerCase())
                    matches = false;
            }
            if (matches && target.wmInstance) {
                const currentInstance = this._wmInstanceOf(win);
                if (currentInstance
                    && currentInstance.toLowerCase() !== target.wmInstance.toLowerCase())
                    matches = false;
            }
            if (matches)
                return win;
        }
        return null;
    }

    _isMinimized(win) {
        try {
            if (typeof win?.get_minimized === 'function')
                return Boolean(win.get_minimized());
        } catch (_e) {
        }
        try {
            return Boolean(win?.minimized);
        } catch (_e) {
            return false;
        }
    }

    _isAutoPasteEnabled() {
        try {
            return Boolean(this._settings?.get_boolean('auto-paste'));
        } catch (_e) {
            return false;
        }
    }

    _logAutoPaste(writeId, ok, reason) {
        console.log(`[clip-kit] auto_paste write_id=${writeId} ok=${ok} reason=${reason}`);
    }

    _clearPendingTimers(pending) {
        if (!pending || !pending.timers)
            return;
        for (const id of pending.timers) {
            try {
                GLib.source_remove(id);
            } catch (_e) {
            }
        }
        pending.timers.length = 0;
    }

    _removePendingTimer(pending, id) {
        if (!pending || !pending.timers)
            return;
        const index = pending.timers.indexOf(id);
        if (index >= 0)
            pending.timers.splice(index, 1);
    }

    _addPendingTimer(pending, delayMs, callback) {
        let timerId = 0;
        timerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, delayMs, () => {
            this._removePendingTimer(pending, timerId);
            if (!this._isPendingActive(pending))
                return GLib.SOURCE_REMOVE;
            try {
                callback();
            } catch (_e) {
                this._completeAutoPaste(pending, false, 'inject_failed');
            }
            return GLib.SOURCE_REMOVE;
        });
        pending.timers.push(timerId);
        return timerId;
    }

    _isPendingActive(pending) {
        return Boolean(this._enabled)
            && Boolean(pending)
            && !pending.cancelled
            && this._pendingPaste === pending
            && pending.generation === this._pasteGeneration;
    }

    _completeAutoPaste(pending, ok, reason) {
        if (!pending)
            return;
        if (this._pendingPaste === pending)
            this._pendingPaste = null;
        if (pending.cancelled)
            return;
        pending.cancelled = true;
        this._clearPendingTimers(pending);
        this._logAutoPaste(pending.writeId, ok, reason);
        if (!ok)
            this._pasteGeneration++;
    }

    _cancelAutoPaste(reason) {
        const pending = this._pendingPaste;
        if (!pending)
            return;
        this._completeAutoPaste(pending, false, reason);
    }

    _pendingOwnerChanged() {
        const pending = this._pendingPaste;
        if (!pending || pending.cancelled)
            return;
        pending.ownerChanges++;
        if (pending.ownerChanges > 1) {
            this._cancelAutoPaste('clipboard_changed');
            return;
        }
        const expected = this._pendingWrite;
        if (!expected || Date.now() > expected.deadlineMs)
            this._cancelAutoPaste('clipboard_changed');
    }

    _scheduleAutoPaste(writeId) {
        if (!this._enabled)
            return;
        if (!this._isAutoPasteEnabled())
            return;
        const target = this._lastFocusTarget;
        if (!target) {
            this._logAutoPaste(writeId, false, 'no_target');
            return;
        }
        const live = this._findLiveTargetWindow(target);
        if (!live || this._isPanelWindow(live)) {
            this._logAutoPaste(writeId, false, 'no_target');
            return;
        }
        if (this._isMinimized(live)) {
            this._logAutoPaste(writeId, false, 'target_minimized');
            return;
        }
        this._cancelAutoPaste('superseded');
        const generation = ++this._pasteGeneration;
        const pending = {
            writeId,
            generation,
            target: {...target, win: live},
            timers: [],
            cancelled: false,
            stage: 'scheduled',
            ownerChanges: 0,
            selfWriteConfirmed: false,
        };
        this._pendingPaste = pending;
        this._addPendingTimer(pending, AUTO_PASTE_START_DELAY_MS, () => {
            this._beginAutoPaste(pending);
        });
    }

    _beginAutoPaste(pending) {
        if (!this._isPendingActive(pending))
            return;
        if (!this._isAutoPasteEnabled()) {
            this._completeAutoPaste(pending, false, 'disabled');
            return;
        }
        const live = this._findLiveTargetWindow(pending.target);
        if (!live || this._isPanelWindow(live)) {
            this._completeAutoPaste(pending, false, 'no_target');
            return;
        }
        if (this._isMinimized(live)) {
            this._completeAutoPaste(pending, false, 'target_minimized');
            return;
        }
        pending.target.win = live;
        pending.stage = 'waiting_focus';
        if (this._sameWindow(global.display.focus_window, live)) {
            this._confirmAutoPasteFocus(pending);
            return;
        }
        try {
            try {
                global.stage.set_key_focus(null);
            } catch (_e) {
            }
            if (typeof Main.activateWindow === 'function')
                Main.activateWindow(live);
            else
                live.activate(global.get_current_time());
        } catch (_e) {
            this._completeAutoPaste(pending, false, 'focus_mismatch');
            return;
        }
        this._addPendingTimer(pending, AUTO_PASTE_FOCUS_TIMEOUT_MS, () => {
            if (pending.stage === 'waiting_focus')
                this._completeAutoPaste(pending, false, 'focus_mismatch');
        });
    }

    _confirmAutoPasteFocus(pending) {
        if (!this._isPendingActive(pending) || pending.stage !== 'waiting_focus')
            return;
        pending.stage = 'stabilizing';
        this._addPendingTimer(pending, AUTO_PASTE_STABILIZE_MS, () => {
            this._finishAutoPaste(pending);
        });
    }

    _onPendingFocusChanged() {
        const pending = this._pendingPaste;
        if (!pending || pending.cancelled)
            return;
        if (pending.stage !== 'waiting_focus' && pending.stage !== 'stabilizing')
            return;
        const focus = global.display.focus_window;
        if (!focus)
            return;
        if (this._sameWindow(focus, pending.target.win)) {
            if (pending.stage === 'waiting_focus')
                this._confirmAutoPasteFocus(pending);
            return;
        }
        this._completeAutoPaste(pending, false, 'focus_mismatch');
    }

    _ensureVirtualKeyboard() {
        if (this._virtualKeyboard)
            return this._virtualKeyboard;
        try {
            const backend = global.stage?.context?.get_backend?.();
            const seat = backend?.get_default_seat?.();
            if (!seat || typeof seat.create_virtual_device !== 'function')
                return null;
            const device = seat.create_virtual_device(
                Clutter.InputDeviceType.KEYBOARD_DEVICE,
            );
            if (!device || typeof device.notify_key !== 'function')
                return null;
            this._virtualKeyboard = device;
            return device;
        } catch (_e) {
            return null;
        }
    }

    _finishAutoPaste(pending) {
        if (!this._isPendingActive(pending) || pending.stage !== 'stabilizing')
            return;
        if (!this._isAutoPasteEnabled()) {
            this._completeAutoPaste(pending, false, 'disabled');
            return;
        }
        const live = this._findLiveTargetWindow(pending.target);
        if (!live || this._isPanelWindow(live)) {
            this._completeAutoPaste(pending, false, 'no_target');
            return;
        }
        if (this._isMinimized(live)) {
            this._completeAutoPaste(pending, false, 'target_minimized');
            return;
        }
        pending.target.win = live;
        if (!this._sameWindow(global.display.focus_window, live)) {
            this._completeAutoPaste(pending, false, 'focus_mismatch');
            return;
        }
        let accelerator = '';
        try {
            const defaultAccelerator = this._settings.get_string('default-paste-keybinding');
            const bindings = this._settings.get_strv('paste-keybindings');
            accelerator = resolvePasteAccelerator(
                bindings,
                this._wmClassOf(live) || pending.target.wmClass,
                this._wmInstanceOf(live) || pending.target.wmInstance,
                defaultAccelerator,
            );
        } catch (_e) {
            this._completeAutoPaste(pending, false, 'invalid_shortcut');
            return;
        }
        const sequence = buildKeySequence(accelerator);
        if (!sequence) {
            this._completeAutoPaste(pending, false, 'invalid_shortcut');
            return;
        }
        const device = this._ensureVirtualKeyboard();
        if (!device) {
            this._completeAutoPaste(pending, false, 'device_unavailable');
            return;
        }
        // Final synchronous re-check before injecting any key event.
        if (!this._isPendingActive(pending))
            return;
        if (!this._isAutoPasteEnabled()) {
            this._completeAutoPaste(pending, false, 'disabled');
            return;
        }
        const focusNow = global.display.focus_window;
        if (!this._sameWindow(focusNow, live) || this._isPanelWindow(focusNow)) {
            this._completeAutoPaste(pending, false, 'focus_mismatch');
            return;
        }
        try {
            for (const event of sequence) {
                device.notify_key(
                    GLib.get_monotonic_time(),
                    event.keycode,
                    event.pressed ? Clutter.KeyState.PRESSED : Clutter.KeyState.RELEASED,
                );
            }
        } catch (_e) {
            this._virtualKeyboard = null;
            this._completeAutoPaste(pending, false, 'inject_failed');
            return;
        }
        this._completeAutoPaste(pending, true, 'injected');
    }

    _setupDbus() {
        try {
            const iface = Gio.DBusNodeInfo.new_for_xml(IFACE_XML).interfaces[0];
            this._registrationId = this._dbusConn.register_object(
                EXT_OBJECT_PATH,
                iface,
                (_connection, _sender, _objectPath, _interfaceName, methodName, params, invocation) => {
                    this._onMethod(methodName, params, invocation);
                },
                null,
                null,
            );
            this._ownerId = Gio.bus_own_name_on_connection(
                this._dbusConn,
                EXT_BUS_NAME,
                Gio.BusNameOwnerFlags.NONE,
                null,
                null,
            );
        } catch (e) {
            console.debug(`[clip-kit] dbus export failed: ${String(e.code ?? 'error')}`);
        }
    }

    _onMethod(methodName, params, invocation) {
        try {
            const args = params ? params.deepUnpack() : [];
            switch (methodName) {
            case 'GetInfo':
                this._reply(invocation, new GLib.Variant('(s)', [JSON.stringify({
                    protocol: PROTOCOL_VERSION,
                    uuid: EXTENSION_UUID,
                    shell: PACKAGE_VERSION,
                })]));
                break;
            case 'ActivatePanel':
                this._handleActivatePanel(String(args[0] ?? ''), Boolean(args[1]), invocation);
                break;
            case 'SetClipboard':
                this._handleSetClipboard(
                    String(args[0] ?? ''),
                    Number(args[1] ?? 0),
                    String(args[2] ?? ''),
                    Number(args[3] ?? 0),
                    invocation,
                );
                break;
            case 'GetAutoPasteConfig':
                this._handleGetAutoPasteConfig(invocation);
                break;
            case 'SetAutoPasteConfig':
                this._handleSetAutoPasteConfig(
                    Boolean(args[0]),
                    args[1],
                    args[2],
                    invocation,
                );
                break;
            default:
                this._reply(invocation, new GLib.Variant('(b)', [false]));
            }
        } catch (e) {
            console.debug(`[clip-kit] method ${methodName} failed: ${String(e.code ?? 'error')}`);
            try {
                if (methodName === 'GetInfo')
                    this._reply(invocation, new GLib.Variant('(s)', ['{}']));
                else
                    this._reply(invocation, new GLib.Variant('(b)', [false]));
            } catch (_e) {
            }
        }
    }

    _reply(invocation, variant) {
        try {
            invocation.return_value(variant);
        } catch (_e) {
        }
    }

    _handleGetAutoPasteConfig(invocation) {
        let payload;
        try {
            if (!this._settings)
                throw new Error('settings unavailable');
            payload = {
                ok: true,
                config: {
                    auto_paste: Boolean(this._settings.get_boolean('auto-paste')),
                    default_paste_keybinding: String(
                        this._settings.get_string('default-paste-keybinding'),
                    ),
                    paste_keybindings: this._settings
                        .get_strv('paste-keybindings')
                        .map(String),
                },
            };
        } catch (_e) {
            payload = {ok: false, error: 'settings_read_failed'};
        }
        this._reply(invocation, new GLib.Variant('(s)', [JSON.stringify(payload)]));
    }

    _handleSetAutoPasteConfig(autoPaste, defaultAccelerator, bindings, invocation) {
        let result = {ok: false, error: 'settings_write_failed'};
        try {
            if (!this._settings)
                throw new Error('settings unavailable');
            const normalizedDefault = normalizeAccelerator(defaultAccelerator);
            if (normalizedDefault === null) {
                result = {ok: false, error: 'invalid_shortcut'};
            } else {
                const normalizedBindings = validatePasteBindings(bindings ?? []);
                if (!normalizedBindings.ok) {
                    result = {ok: false, error: 'invalid_bindings'};
                } else {
                    const previousAuto = this._settings.get_boolean('auto-paste');
                    const previousDefault = this._settings.get_string(
                        'default-paste-keybinding',
                    );
                    const previousBindings = this._settings.get_strv('paste-keybindings');
                    try {
                        const appliedAuto = this._settings.set_boolean(
                            'auto-paste',
                            Boolean(autoPaste),
                        );
                        const appliedDefault = this._settings.set_string(
                            'default-paste-keybinding',
                            normalizedDefault,
                        );
                        const appliedBindings = this._settings.set_strv(
                            'paste-keybindings',
                            normalizedBindings.bindings,
                        );
                        if (!appliedAuto || !appliedDefault || !appliedBindings)
                            throw new Error('settings write rejected');
                        Gio.Settings.sync();
                        result = {ok: true, error: ''};
                    } catch (_writeError) {
                        try {
                            this._settings.set_boolean('auto-paste', previousAuto);
                            this._settings.set_string(
                                'default-paste-keybinding',
                                previousDefault,
                            );
                            this._settings.set_strv(
                                'paste-keybindings',
                                previousBindings,
                            );
                            Gio.Settings.sync();
                        } catch (_restoreError) {
                        }
                        result = {ok: false, error: 'settings_write_failed'};
                    }
                }
            }
        } catch (_e) {
            result = {ok: false, error: 'settings_write_failed'};
        }
        this._reply(invocation, new GLib.Variant('(s)', [JSON.stringify(result)]));
    }

    _currentUid() {
        if (this._cachedUid !== undefined)
            return this._cachedUid;
        let uid = null;
        try {
            const info = Gio.File.new_for_path('/proc/self').query_info(
                'unix::uid', Gio.FileQueryInfoFlags.NONE, null);
            uid = info.get_attribute_uint32('unix::uid');
        } catch (_e) {
            uid = null;
        }
        this._cachedUid = uid;
        return uid;
    }

    _validatedSpoolDir() {
        const runtime = GLib.getenv('XDG_RUNTIME_DIR');
        if (!runtime || runtime.length === 0)
            return null;
        const uid = this._currentUid();
        if (uid === null)
            return null;
        const dir = GLib.build_filenamev([runtime, 'clip-kit', 'spool']);
        const parent = GLib.path_get_dirname(dir);
        try {
            const nofollow = Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS;
            const runtimeInfo = Gio.File.new_for_path(runtime).query_info(
                'standard::type,unix::uid', nofollow, null);
            if (runtimeInfo.get_file_type() !== Gio.FileType.DIRECTORY)
                return null;
            if (runtimeInfo.get_attribute_uint32('unix::uid') !== uid)
                return null;
            if (GLib.mkdir_with_parents(parent, 0o700) !== 0)
                return null;
            if (GLib.mkdir_with_parents(dir, 0o700) !== 0)
                return null;
            const parentInfo = Gio.File.new_for_path(parent).query_info(
                'standard::type,unix::mode,unix::uid', nofollow, null);
            const dirInfo = Gio.File.new_for_path(dir).query_info(
                'standard::type,unix::mode,unix::uid', nofollow, null);
            if (parentInfo.get_file_type() !== Gio.FileType.DIRECTORY
                || dirInfo.get_file_type() !== Gio.FileType.DIRECTORY)
                return null;
            if (parentInfo.get_attribute_uint32('unix::uid') !== uid
                || dirInfo.get_attribute_uint32('unix::uid') !== uid)
                return null;
            if ((parentInfo.get_attribute_uint32('unix::mode') & 0o777) !== 0o700
                || (dirInfo.get_attribute_uint32('unix::mode') & 0o777) !== 0o700)
                return null;
            return dir;
        } catch (_e) {
            return null;
        }
    }

    _cleanupStaleSpool() {
        const dir = this._validatedSpoolDir();
        if (!dir)
            return;
        const options = Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS;
        try {
            Gio.File.new_for_path(dir).enumerate_children_async(
                'standard::name,standard::type,time::modified',
                options,
                GLib.PRIORITY_DEFAULT,
                this._spoolCancellable,
                (folder, res) => {
                    let enumerator;
                    try {
                        enumerator = folder.enumerate_children_finish(res);
                    } catch (_e) {
                        return;
                    }
                    this._cleanupSpoolBatch(enumerator, dir);
                },
            );
        } catch (e) {
            console.debug(`[clip-kit] spool cleanup failed: ${String(e.code ?? 'error')}`);
        }
    }

    _closeEnumerator(enumerator) {
        try {
            enumerator.close(null);
        } catch (_e) {
        }
    }

    _cleanupSpoolBatch(enumerator, dir) {
        try {
            enumerator.next_files_async(
                32,
                GLib.PRIORITY_DEFAULT,
                this._spoolCancellable,
                (e, res) => {
                    let infos;
                    try {
                        infos = e.next_files_finish(res);
                    } catch (_e) {
                        this._closeEnumerator(enumerator);
                        return;
                    }
                    if (!infos || infos.length === 0) {
                        this._closeEnumerator(enumerator);
                        return;
                    }
                    const nowSec = Date.now() / 1000;
                    for (const info of infos) {
                        const name = info.get_name();
                        if (!name)
                            continue;
                        const isSpool = /^s-[0-9]+-[0-9a-fA-F-]+\.bin$/.test(name);
                        const isGioTemp = name.startsWith('.goutputstream-');
                        if (!isSpool && !isGioTemp)
                            continue;
                        if (info.get_file_type() !== Gio.FileType.REGULAR)
                            continue;
                        let modified = 0;
                        try {
                            modified = info.get_attribute_uint64('time::modified');
                        } catch (_e) {
                            modified = 0;
                        }
                        if (modified > 0 && nowSec - modified > 3600) {
                            try {
                                Gio.File.new_for_path(
                                    GLib.build_filenamev([dir, name]),
                                ).delete_async(GLib.PRIORITY_DEFAULT, this._spoolCancellable, null);
                            } catch (_e) {
                            }
                        }
                    }
                    this._cleanupSpoolBatch(enumerator, dir);
                },
            );
        } catch (e) {
            this._closeEnumerator(enumerator);
            console.debug(`[clip-kit] spool cleanup batch failed: ${String(e.code ?? 'error')}`);
        }
    }

    _nextSpoolPath() {
        const dir = this._validatedSpoolDir();
        if (!dir)
            return null;
        this._spoolCounter++;
        let rand;
        try {
            rand = GLib.uuid_string_random();
        } catch (_e) {
            rand = `${Date.now()}-${Math.random().toString(16).slice(2)}`;
        }
        return GLib.build_filenamev([dir, `s-${this._spoolCounter}-${rand}.bin`]);
    }

    _isValidSpoolPath(path) {
        if (typeof path !== 'string' || path.length === 0)
            return false;
        const dir = this._validatedSpoolDir();
        if (!dir)
            return false;
        try {
            const full = GLib.canonicalize_filename(path, null);
            if (full !== path)
                return false;
            if (GLib.path_get_dirname(full) !== dir)
                return false;
            const base = GLib.path_get_basename(full);
            return /^s-[0-9]+-[0-9a-fA-F-]+\.bin$/.test(base);
        } catch (_e) {
            return false;
        }
    }

    _canonicalSpoolPath(path) {
        return GLib.canonicalize_filename(path, null);
    }

    _removeFile(path) {
        try {
            Gio.File.new_for_path(path).delete(null);
        } catch (_e) {
        }
    }

    _callAppToggle() {
        try {
            Gio.DBus.session.call(
                APP_BUS_NAME,
                APP_OBJECT_PATH,
                APP_INTERFACE,
                'Toggle',
                null,
                null,
                Gio.DBusCallFlags.NO_AUTO_START,
                TOGGLE_TIMEOUT_MS,
                null,
                (conn, res) => {
                    try {
                        conn.call_finish(res);
                    } catch (e) {
                        console.debug(`[clip-kit] toggle failed: ${String(e.code ?? 'error')}`);
                        try {
                            Main.notify('clip-kit', '剪贴板服务未运行');
                        } catch (_e) {
                        }
                    }
                },
            );
        } catch (e) {
            console.debug(`[clip-kit] toggle dispatch failed: ${String(e.code ?? 'error')}`);
            try {
                Main.notify('clip-kit', '剪贴板服务未运行');
            } catch (_e) {
            }
        }
    }

    _onClipboardChanged() {
        const gen = ++this._captureGen;
        if (this._pendingWrite && Date.now() > this._pendingWrite.deadlineMs)
            this._pendingWrite = null;
        this._pendingOwnerChanged();
        let mimes;
        try {
            mimes = St.Clipboard.get_default().get_mimetypes(St.ClipboardType.CLIPBOARD);
        } catch (e) {
            console.debug(`[clip-kit] get_mimetypes failed: ${String(e.code ?? 'error')}`);
            return;
        }
        const list = Array.isArray(mimes) ? mimes : [];
        if (PASSWORD_HINT_MIMES.some(hint => list.includes(hint))) {
            console.debug('[clip-kit] skipped confidential clipboard offer');
            return;
        }

        let requestMime = null;
        let sendMime = null;
        let limit = 0;
        if (list.includes('image/png')) {
            requestMime = 'image/png';
            sendMime = 'image/png';
            limit = MAX_IMAGE_BYTES;
        } else if (list.includes('image/jpeg')) {
            requestMime = 'image/jpeg';
            sendMime = 'image/jpeg';
            limit = MAX_IMAGE_BYTES;
        } else {
            const found = CLIPBOARD_MIME_CANDIDATES.find(mime => list.includes(mime));
            if (found) {
                requestMime = found;
                sendMime = 'text/plain;charset=utf-8';
                limit = MAX_TEXT_BYTES;
            }
        }
        if (!requestMime)
            return;

        try {
            St.Clipboard.get_default().get_content(
                St.ClipboardType.CLIPBOARD,
                requestMime,
                (_clipboard, bytes) => {
                    try {
                        if (!this._enabled || gen !== this._captureGen || !bytes)
                            return;
                        const size = bytes.get_size();
                        if (size <= 0 || size > limit) {
                            console.debug(`[clip-kit] skipped capture mime=${sendMime} size=${size}`);
                            return;
                        }
                        const owned = bytes.ref();
                        let hintWriteId = 0;
                        const pending = this._pendingWrite;
                        if (pending && Date.now() <= pending.deadlineMs
                            && pending.mime === sendMime && pending.size === size) {
                            hintWriteId = pending.writeId;
                            this._pendingWrite = null;
                        }
                        const paste = this._pendingPaste;
                        if (paste && !paste.cancelled && paste.ownerChanges > 0) {
                            if (hintWriteId === 0) {
                                this._cancelAutoPaste('clipboard_changed');
                            } else {
                                paste.selfWriteConfirmed = true;
                            }
                        }
                        this._writeSpoolAndSend(sendMime, owned, hintWriteId, gen);
                    } catch (e) {
                        console.debug(`[clip-kit] capture content failed: ${String(e.code ?? 'error')}`);
                    }
                },
            );
        } catch (e) {
            console.debug(`[clip-kit] get_content failed: ${String(e.code ?? 'error')}`);
        }
    }

    _writeSpoolAndSend(mime, bytes, hintWriteId, gen) {
        if (!this._enabled || gen !== this._captureGen)
            return;
        const path = this._nextSpoolPath();
        if (!path)
            return;
        const file = Gio.File.new_for_path(path);
        const flags = Gio.FileCreateFlags.PRIVATE | Gio.FileCreateFlags.REPLACE_DESTINATION;
        try {
            file.replace_contents_bytes_async(
                bytes,
                null,
                false,
                flags,
                null,
                (f, res) => {
                    try {
                        f.replace_contents_finish(res);
                    } catch (_e) {
                        console.debug('[clip-kit] spool write failed');
                        this._removeFile(path);
                        return;
                    }
                    if (!this._enabled || gen !== this._captureGen) {
                        this._removeFile(path);
                        return;
                    }
                    let params;
                    try {
                        params = new GLib.Variant('(stst)', [
                            mime,
                            Number(bytes.get_size()),
                            path,
                            hintWriteId,
                        ]);
                    } catch (_e) {
                        console.debug('[clip-kit] capture variant failed');
                        this._removeFile(path);
                        return;
                    }
                    try {
                        Gio.DBus.session.call(
                            APP_BUS_NAME,
                            APP_OBJECT_PATH,
                            APP_INTERFACE,
                            'Capture',
                            params,
                            null,
                            Gio.DBusCallFlags.NO_AUTO_START,
                            CAPTURE_CALL_TIMEOUT_MS,
                            null,
                            (conn, callRes) => {
                                let accepted = false;
                                try {
                                    const reply = conn.call_finish(callRes);
                                    const unpacked = reply ? reply.deepUnpack() : [];
                                    accepted = Boolean(unpacked && unpacked[0]);
                                    this._captureFailLogged = false;
                                } catch (_e) {
                                    if (!this._captureFailLogged) {
                                        this._captureFailLogged = true;
                                        console.debug('[clip-kit] capture call failed');
                                    }
                                }
                                // On success the app worker consumes and removes the spool file;
                                // only clean up ourselves when the call failed or was rejected.
                                if (!accepted)
                                    this._removeFile(path);
                            },
                        );
                    } catch (_e) {
                        console.debug('[clip-kit] capture dispatch failed');
                        this._removeFile(path);
                    }
                },
            );
        } catch (e) {
            console.debug(`[clip-kit] spool write dispatch failed: ${String(e.code ?? 'error')}`);
            this._removeFile(path);
        }
    }

    _closeRequestStream(request) {
        const stream = request.stream;
        if (!stream)
            return;
        if (stream.has_pending())
            return; // The in-flight read callback closes the stream after cancellation.
        request.stream = null;
        try {
            stream.close_async(GLib.PRIORITY_DEFAULT, null, null);
        } catch (_e) {
        }
    }

    _handleSetClipboard(mime, size, spoolPath, writeId, invocation) {
        this._cancelAutoPaste('superseded');
        const request = {
            done: false,
            invocation,
            cancellable: new Gio.Cancellable(),
            timerId: 0,
            path: null,
            stream: null,
        };
        const finish = ok => {
            if (request.done)
                return;
            request.done = true;
            if (request.timerId) {
                try {
                    GLib.source_remove(request.timerId);
                } catch (_e) {
                }
                request.timerId = 0;
            }
            this._requests.delete(request);
            if (!ok) {
                try {
                    request.cancellable.cancel();
                } catch (_e) {
                }
            }
            this._closeRequestStream(request);
            this._reply(invocation, new GLib.Variant('(b)', [ok]));
        };
        const fail = () => {
            if (request.done)
                return;
            this._closeRequestStream(request);
            if (request.path)
                this._removeFile(request.path);
            finish(false);
        };
        this._requests.add(request);
        request.timerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 4000, () => {
            request.timerId = 0;
            fail();
            return GLib.SOURCE_REMOVE;
        });

        if (!this._isValidSpoolPath(spoolPath)) {
            finish(false);
            return;
        }
        const path = this._canonicalSpoolPath(spoolPath);
        request.path = path;
        const limit = mime === 'text/plain;charset=utf-8'
            ? MAX_TEXT_BYTES
            : IMAGE_MIMES.includes(mime) ? MAX_IMAGE_BYTES : 0;
        if (!limit || size <= 0 || size > limit
            || !Number.isSafeInteger(writeId) || writeId < 0) {
            fail();
            return;
        }

        let fd = -1;
        try {
            fd = GLib.open(
                path,
                LINUX_O_RDONLY | LINUX_O_CLOEXEC | LINUX_O_NOFOLLOW | LINUX_O_NONBLOCK,
                0,
            );
            if (fd < 0) {
                console.debug('[clip-kit] spool open failed');
                fail();
                return;
            }
            const info = Gio.File.new_for_path(`/proc/self/fd/${fd}`).query_info(
                'standard::type,standard::size,unix::uid',
                Gio.FileQueryInfoFlags.NONE,
                null,
            );
            const uid = this._currentUid();
            if (uid === null
                || info.get_file_type() !== Gio.FileType.REGULAR
                || info.get_size() !== size
                || info.get_attribute_uint32('unix::uid') !== uid) {
                GLib.close(fd);
                fail();
                return;
            }
            let stream;
            try {
                stream = new GioUnix.InputStream({fd, close_fd: true});
            } catch (_e) {
                GLib.close(fd);
                fail();
                return;
            }
            request.stream = stream;
            this._readSpoolBounded(stream, size, request, contents => {
                if (request.done || !this._enabled) {
                    fail();
                    return;
                }
                try {
                    St.Clipboard.get_default().set_content(
                        St.ClipboardType.CLIPBOARD,
                        mime,
                        GLib.Bytes.new(contents),
                    );
                    this._pendingWrite = {
                        writeId,
                        mime,
                        size,
                        deadlineMs: Date.now() + SELF_WRITE_WINDOW_MS,
                    };
                } catch (_e) {
                    console.debug('[clip-kit] SetClipboard failed');
                    fail();
                    return;
                }
                this._removeFile(path);
                this._scheduleAutoPaste(writeId);
                finish(true);
            }, fail);
        } catch (e) {
            if (fd >= 0 && !request.stream) {
                try {
                    GLib.close(fd);
                } catch (_e) {
                }
            }
            console.debug(`[clip-kit] spool open dispatch failed: ${String(e.code ?? 'error')}`);
            fail();
        }
    }

    _readSpoolBounded(stream, size, request, onDone, onFail) {
        const chunks = [];
        let total = 0;
        const readNext = () => {
            if (request.done || !this._enabled) {
                this._closeRequestStream(request);
                onFail();
                return;
            }
            stream.read_bytes_async(
                size + 1 - total,
                GLib.PRIORITY_DEFAULT,
                request.cancellable,
                (s, r) => {
                    let gb;
                    try {
                        gb = s.read_bytes_finish(r);
                    } catch (_e) {
                        this._closeRequestStream(request);
                        onFail();
                        return;
                    }
                    const n = gb.get_size();
                    if (n === 0) {
                        this._closeRequestStream(request);
                        if (total !== size) {
                            onFail();
                            return;
                        }
                        const merged = new Uint8Array(total);
                        let offset = 0;
                        for (const chunk of chunks) {
                            merged.set(chunk, offset);
                            offset += chunk.length;
                        }
                        onDone(merged);
                        return;
                    }
                    if (total + n > size) {
                        this._closeRequestStream(request);
                        onFail();
                        return;
                    }
                    chunks.push(gb.get_data());
                    total += n;
                    readNext();
                },
            );
        };
        readNext();
    }

    _findWindow(appId) {
        if (typeof appId !== 'string' || appId.length === 0)
            return null;
        let actors = [];
        try {
            actors = global.get_window_actors();
        } catch (_e) {
            actors = [];
        }
        for (const actor of actors) {
            let win = null;
            try {
                win = actor.meta_window ?? actor.get_meta_window?.();
            } catch (_e) {
                continue;
            }
            if (!win)
                continue;
            try {
                if (win.get_wm_class() === appId || win.get_wm_class_instance?.() === appId)
                    return win;
            } catch (_e) {
            }
        }
        return null;
    }

    _focusedMonitorArea(excludeWindow = null) {
        try {
            const monitors = Array.isArray(Main.layoutManager.monitors)
                ? Main.layoutManager.monitors
                : [];
            const findMonitor = index => {
                if (typeof index !== 'number' || index < 0)
                    return null;
                return monitors.find(monitor => monitor && monitor.index === index)
                    ?? monitors[index]
                    ?? null;
            };
            const focusWindow = global.display.focus_window;
            let monitor = null;
            const candidates = [
                this._lastFocusMonitor,
                focusWindow && focusWindow !== excludeWindow
                    ? focusWindow.get_monitor?.()
                    : null,
                excludeWindow?.get_monitor?.(),
                Main.layoutManager.focusMonitor,
                Main.layoutManager.primaryMonitor,
                monitors[0],
            ];
            for (const candidate of candidates) {
                if (candidate === null || candidate === undefined)
                    continue;
                if (typeof candidate === 'number') {
                    if (candidate < 0)
                        continue;
                    monitor = findMonitor(candidate) ?? {index: candidate};
                    break;
                }
                if (typeof candidate === 'object') {
                    monitor = candidate;
                    break;
                }
            }
            if (!monitor)
                return null;
            const index = typeof monitor.index === 'number'
                ? monitor.index
                : monitors.indexOf(monitor);
            if (typeof Main.layoutManager.getWorkAreaForMonitor === 'function' && index >= 0) {
                try {
                    const area = Main.layoutManager.getWorkAreaForMonitor(index);
                    if (area && area.width > 0 && area.height > 0)
                        return area;
                } catch (_e) {
                }
            }
            if (typeof monitor.x === 'number' && typeof monitor.y === 'number'
                && monitor.width > 0 && monitor.height > 0) {
                return {
                    x: monitor.x,
                    y: monitor.y,
                    width: monitor.width,
                    height: monitor.height,
                };
            }
            return null;
        } catch (_e) {
            return null;
        }
    }

    _handleActivatePanel(appId, center, invocation) {
        this._cancelAutoPaste('panel_opened');
        // Capture the previous non-panel focus target before the panel activates.
        this._updateFocusTarget();
        const request = {
            done: false,
            invocation,
            timerId: 0,
            activated: false,
        };
        this._activateRequests.add(request);
        this._attemptActivatePanel(request, appId, center, 0);
    }

    _finishActivate(request, result) {
        if (request.done)
            return;
        request.done = true;
        if (request.timerId) {
            try {
                GLib.source_remove(request.timerId);
            } catch (_e) {
            }
            request.timerId = 0;
        }
        this._activateRequests?.delete(request);
        this._reply(request.invocation, new GLib.Variant('(b)', [Boolean(result)]));
    }

    _attemptActivatePanel(request, appId, center, attempt) {
        if (request.done)
            return;
        if (!this._enabled) {
            this._finishActivate(request, request.activated);
            return;
        }
        let result = false;
        let moved = false;
        let targetX = 0;
        let targetY = 0;
        let afterX = 0;
        let afterY = 0;
        let areaInfo = 'none';
        let frameInfo = 'none';
        let errorCode = '';
        let retry = false;
        try {
            const win = this._findWindow(appId);
            const area = center ? this._focusedMonitorArea(win) : null;
            if (area)
                areaInfo = `${area.x},${area.y},${area.width},${area.height}`;
            if (win) {
                if (attempt === 0) {
                    win.activate(global.get_current_time());
                    request.activated = true;
                }
                result = true;
                try {
                    const frame = win.get_frame_rect();
                    frameInfo = `${frame.x},${frame.y},${frame.width},${frame.height}`;
                    if (area && frame.width > 0 && frame.height > 0) {
                        const maxX = Math.max(area.x, area.x + area.width - frame.width);
                        const maxY = Math.max(area.y, area.y + area.height - frame.height);
                        targetX = Math.min(
                            Math.max(
                                Math.round(area.x + (area.width - frame.width) / 2),
                                area.x,
                            ),
                            maxX,
                        );
                        targetY = Math.min(
                            Math.max(
                                Math.round(area.y + (area.height - frame.height) / 2),
                                area.y,
                            ),
                            maxY,
                        );
                        win.move_frame(true, targetX, targetY);
                        moved = true;
                        const after = win.get_frame_rect();
                        afterX = after.x;
                        afterY = after.y;
                    } else if (center && area && attempt < 12) {
                        // The Wayland frame rect is not populated until the window
                        // is mapped; retry briefly before giving up on centering.
                        retry = true;
                    }
                } catch (e) {
                    moved = false;
                    errorCode = String(e.code ?? 'error');
                    if (attempt < 12)
                        retry = true;
                }
            }
        } catch (_e) {
        }
        if (retry) {
            request.timerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 30, () => {
                request.timerId = 0;
                this._attemptActivatePanel(request, appId, center, attempt + 1);
                return GLib.SOURCE_REMOVE;
            });
            return;
        }
        if (result) {
            console.log(`[clip-kit] panel activated app_id=${appId} center_requested=${center} moved=${moved} target=${targetX},${targetY} after=${afterX},${afterY} area=${areaInfo} frame=${frameInfo}${errorCode ? ` error=${errorCode}` : ''}`);
        }
        this._finishActivate(request, result || request.activated);
    }
}