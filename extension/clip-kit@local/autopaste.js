// Pure accelerator/keybinding helpers for the clip-kit auto-paste feature.
//
// This module intentionally has no GI/GNOME imports so it can be unit-tested
// with plain GJS; the extension imports it for WM_CLASS shortcut resolution and
// Clutter virtual-keyboard key sequences.

// Linux evdev keycodes (US physical layout). Only keys that are safe targets
// for a paste accelerator are mapped; anything else is rejected so the
// extension never guesses layouts or synthesizes text.
const KEYCODES = {
    q: 16, w: 17, e: 18, r: 19, t: 20, y: 21, u: 22, i: 23, o: 24, p: 25,
    a: 30, s: 31, d: 32, f: 33, g: 34, h: 35, j: 36, k: 37, l: 38,
    z: 44, x: 45, c: 46, v: 47, b: 48, n: 49, m: 50,
    '1': 2, '2': 3, '3': 4, '4': 5, '5': 6,
    '6': 7, '7': 8, '8': 9, '9': 10, '0': 11,
};

const MODIFIER_CODES = {
    control: 29,
    ctrl: 29,
    primary: 29,
    shift: 42,
    alt: 56,
    mod1: 56,
    super: 125,
    meta: 125,
};

const INSERT_KEYCODE = 110;

export function keycodeFor(name) {
    if (typeof name !== 'string')
        return null;
    const lower = name.toLowerCase();
    if (lower === 'insert')
        return INSERT_KEYCODE;
    if (Object.prototype.hasOwnProperty.call(KEYCODES, lower))
        return KEYCODES[lower];
    return null;
}

export function modifierCodeFor(name) {
    if (typeof name !== 'string')
        return null;
    const lower = name.trim().toLowerCase();
    if (Object.prototype.hasOwnProperty.call(MODIFIER_CODES, lower))
        return MODIFIER_CODES[lower];
    return null;
}

/**
 * Parse an accelerator such as '<Shift><Control>v' into modifier keycodes and
 * a main key keycode. Returns null for empty/unsupported accelerators.
 */
export function parseAccelerator(accelerator) {
    if (typeof accelerator !== 'string')
        return null;
    const text = accelerator.trim();
    if (text.length === 0 || text.length > 128)
        return null;
    let index = 0;
    const modifiers = [];
    while (index < text.length && text[index] === '<') {
        const end = text.indexOf('>', index + 1);
        if (end < 0)
            return null;
        const name = text.slice(index + 1, end);
        const code = modifierCodeFor(name);
        if (code !== null) {
            if (!modifiers.includes(code))
                modifiers.push(code);
            index = end + 1;
            continue;
        }
        // A trailing bracketed key such as '<Shift><Insert>' is the main key.
        if (end === text.length - 1) {
            const key = keycodeFor(name);
            if (key === null)
                return null;
            return {modifiers, key};
        }
        return null;
    }
    const keyName = text.slice(index).trim();
    if (keyName.length === 0)
        return null;
    const key = keycodeFor(keyName);
    if (key === null)
        return null;
    return {modifiers, key};
}

/**
 * Resolve the accelerator string for a window.
 *
 * bindings entries are "WM_CLASS|accelerator" lines; matching is
 * case-insensitive against both wm_class and wm_class_instance. Unknown
 * windows fall back to defaultAccelerator. A matched entry with an empty or
 * invalid accelerator is returned as-is so the caller can report
 * invalid_shortcut rather than silently using another shortcut.
 */
export function resolvePasteAccelerator(bindings, wmClass, wmInstance, defaultAccelerator) {
    const cls = typeof wmClass === 'string' ? wmClass.trim().toLowerCase() : '';
    const instance = typeof wmInstance === 'string' ? wmInstance.trim().toLowerCase() : '';
    if (Array.isArray(bindings)) {
        for (const raw of bindings) {
            if (typeof raw !== 'string')
                continue;
            const line = raw.trim();
            if (line.length === 0)
                continue;
            const sep = line.indexOf('|');
            if (sep <= 0)
                continue;
            const configuredClass = line.slice(0, sep).trim().toLowerCase();
            if (configuredClass.length === 0)
                continue;
            if ((cls.length > 0 && configuredClass === cls)
                || (instance.length > 0 && configuredClass === instance)) {
                return line.slice(sep + 1).trim();
            }
        }
    }
    return typeof defaultAccelerator === 'string'
        ? defaultAccelerator.trim()
        : '';
}

/**
 * Validate and normalize "WM_CLASS|accelerator" binding entries.
 *
 * Empty entries are dropped; every remaining entry must have a non-empty
 * WM_CLASS, a '|' separator and a parseable accelerator. Returns
 * {ok: true, bindings} or {ok: false, error: 'invalid_bindings'}.
 */
export function validatePasteBindings(bindings) {
    if (!Array.isArray(bindings))
        return {ok: false, error: 'invalid_bindings'};
    const normalized = [];
    for (const raw of bindings) {
        if (typeof raw !== 'string')
            return {ok: false, error: 'invalid_bindings'};
        const line = raw.trim();
        if (line.length === 0)
            continue;
        const sep = line.indexOf('|');
        if (sep <= 0)
            return {ok: false, error: 'invalid_bindings'};
        const wmClass = line.slice(0, sep).trim();
        const accelerator = line.slice(sep + 1).trim();
        if (wmClass.length === 0 || wmClass.length > 128)
            return {ok: false, error: 'invalid_bindings'};
        for (const ch of wmClass) {
            const code = ch.codePointAt(0);
            if (code < 0x20 || code === 0x7f || ch === ';' || ch === '|')
                return {ok: false, error: 'invalid_bindings'};
        }
        if (!parseAccelerator(accelerator))
            return {ok: false, error: 'invalid_bindings'};
        normalized.push(`${wmClass}|${accelerator}`);
    }
    return {ok: true, bindings: normalized};
}

/** Validate a default paste accelerator, returning its trimmed form or null. */
export function normalizeAccelerator(accelerator) {
    if (typeof accelerator !== 'string')
        return null;
    const trimmed = accelerator.trim();
    if (!parseAccelerator(trimmed))
        return null;
    return trimmed;
}

/**
 * Expand an accelerator into the ordered [mods pressed..., key pressed, key
 * released, mods released...] evdev key sequence, or null when invalid.
 */
export function buildKeySequence(accelerator) {
    const parsed = parseAccelerator(accelerator);
    if (!parsed)
        return null;
    const events = [];
    for (const code of parsed.modifiers)
        events.push({keycode: code, pressed: true});
    events.push({keycode: parsed.key, pressed: true});
    events.push({keycode: parsed.key, pressed: false});
    for (let i = parsed.modifiers.length - 1; i >= 0; i--)
        events.push({keycode: parsed.modifiers[i], pressed: false});
    return events;
}
