#!/usr/bin/env gjs -m
// Pure unit tests for extension/clip-kit@local/autopaste.js.
// Run with: gjs -m scripts/test_autopaste.js

import {
    buildKeySequence,
    keycodeFor,
    modifierCodeFor,
    normalizeAccelerator,
    parseAccelerator,
    resolvePasteAccelerator,
    validatePasteBindings,
} from '../extension/clip-kit@local/autopaste.js';

let failures = 0;

function check(name, condition, detail = '') {
    if (condition) {
        print(`[PASS] ${name}`);
    } else {
        failures++;
        print(`[FAIL] ${name}${detail ? `: ${detail}` : ''}`);
    }
}

function sameEvents(actual, expected) {
    if (!actual || !expected || actual.length !== expected.length)
        return false;
    return actual.every((event, index) => {
        const other = expected[index];
        return event.keycode === other.keycode && event.pressed === other.pressed;
    });
}

check('keycode letters', keycodeFor('v') === 47 && keycodeFor('A') === 30 && keycodeFor('q') === 16);
check('keycode digits', keycodeFor('1') === 2 && keycodeFor('0') === 11 && keycodeFor('9') === 10);
check('keycode insert', keycodeFor('Insert') === 110 && keycodeFor('INSERT') === 110);
check('keycode unsupported', keycodeFor('space') === null && keycodeFor('é') === null && keycodeFor('') === null);
check('modifier aliases', modifierCodeFor('Control') === 29 && modifierCodeFor('Ctrl') === 29
    && modifierCodeFor('Primary') === 29 && modifierCodeFor('Shift') === 42
    && modifierCodeFor('Alt') === 56 && modifierCodeFor('Mod1') === 56
    && modifierCodeFor('Super') === 125 && modifierCodeFor('Meta') === 125);
check('modifier unknown', modifierCodeFor('Hyper') === null);

const defaultCtrlV = parseAccelerator('<Control>v');
check('parse default control v', defaultCtrlV
    && defaultCtrlV.key === 47
    && defaultCtrlV.modifiers.length === 1
    && defaultCtrlV.modifiers[0] === 29);

const shiftCtrlV = parseAccelerator('<Shift><Control>v');
check('parse shift control v', shiftCtrlV
    && shiftCtrlV.key === 47
    && shiftCtrlV.modifiers.length === 2
    && shiftCtrlV.modifiers[0] === 42
    && shiftCtrlV.modifiers[1] === 29);

check('parse shift insert', sameEvents(buildKeySequence('<Shift><Insert>'), [
    {keycode: 42, pressed: true},
    {keycode: 110, pressed: true},
    {keycode: 110, pressed: false},
    {keycode: 42, pressed: false},
]));

check('parse order preserved', sameEvents(buildKeySequence('<Shift><Control>v'), [
    {keycode: 42, pressed: true},
    {keycode: 29, pressed: true},
    {keycode: 47, pressed: true},
    {keycode: 47, pressed: false},
    {keycode: 29, pressed: false},
    {keycode: 42, pressed: false},
]));

check('parse duplicate modifier deduped', sameEvents(buildKeySequence('<Control><Ctrl>v'), [
    {keycode: 29, pressed: true},
    {keycode: 47, pressed: true},
    {keycode: 47, pressed: false},
    {keycode: 29, pressed: false},
]));

check('parse lowercase/case-insensitive key', parseAccelerator('<ctrl>V')?.key === 47);
check('parse empty invalid', parseAccelerator('') === null && parseAccelerator('   ') === null);
check('parse modifier only invalid', parseAccelerator('<Control>') === null);
check('parse unknown modifier invalid', parseAccelerator('<Hyper>v') === null);
check('parse unknown key invalid', parseAccelerator('<Control>space') === null);
check('parse malformed bracket invalid', parseAccelerator('<Control v') === null);
check('parse multi-char key invalid', parseAccelerator('<Control>vv') === null);
check('parse non-string invalid', parseAccelerator(null) === null && parseAccelerator(42) === null);

const defaults = [
    'kitty|<Shift><Control>v',
    'Alacritty|<Shift><Control>v',
    'org.gnome.Terminal|<Shift><Control>v',
    'org.gnome.Ptyxis|<Shift><Control>v',
    'xterm|<Shift><Insert>',
];
check('resolve exact wm_class', resolvePasteAccelerator(defaults, 'kitty', 'kitty', '<Control>v') === '<Shift><Control>v');
check('resolve case-insensitive wm_class', resolvePasteAccelerator(defaults, 'ALACRITTY', 'alacritty', '<Control>v') === '<Shift><Control>v');
check('resolve instance match', resolvePasteAccelerator(defaults, 'Other', 'xterm', '<Control>v') === '<Shift><Insert>');
check('resolve unknown default', resolvePasteAccelerator(defaults, 'TextEditor', 'texteditor', '<Control>v') === '<Control>v');
check('resolve empty bindings default', resolvePasteAccelerator([], 'kitty', 'kitty', '<Control>v') === '<Control>v');
check('resolve invalid list default', resolvePasteAccelerator(null, 'kitty', 'kitty', '<Control>v') === '<Control>v');
check('resolve matched empty accelerator preserved', resolvePasteAccelerator(['kitty|'], 'kitty', 'kitty', '<Control>v') === '');
check('resolve matched invalid accelerator preserved', resolvePasteAccelerator(['foo|nonsense'], 'foo', 'foo', '<Control>v') === 'nonsense');
check('resolve skips malformed lines', resolvePasteAccelerator(['no-separator', ' |x', 'kitty|<Shift><Control>v'], 'kitty', 'kitty', '<Control>v') === '<Shift><Control>v');
check('resolve trims whitespace', resolvePasteAccelerator([' kitty | <Shift><Insert> '], 'kitty', 'kitty', '<Control>v') === '<Shift><Insert>');

check('build sequence invalid returns null', buildKeySequence('<Control>space') === null);

check('normalize accelerator trims valid', normalizeAccelerator(' <Control>v ') === '<Control>v');
check('normalize accelerator rejects invalid', normalizeAccelerator('nonsense') === null
    && normalizeAccelerator('') === null && normalizeAccelerator(null) === null);

const validBindings = validatePasteBindings([' kitty | <Shift><Control>v ', '', 'xterm|<Shift><Insert>']);
check('validate bindings normalizes', validBindings.ok === true
    && validBindings.bindings.length === 2
    && validBindings.bindings[0] === 'kitty|<Shift><Control>v'
    && validBindings.bindings[1] === 'xterm|<Shift><Insert>');
check('validate bindings empty list', validatePasteBindings([]).ok === true
    && validatePasteBindings([]).bindings.length === 0);
check('validate bindings rejects missing separator', validatePasteBindings(['kitty']).ok === false
    && validatePasteBindings(['kitty']).error === 'invalid_bindings');
check('validate bindings rejects empty class', validatePasteBindings([' |<Control>v']).ok === false);
check('validate bindings rejects invalid accelerator', validatePasteBindings(['kitty|nonsense']).ok === false);
check('validate bindings rejects empty accelerator', validatePasteBindings(['kitty|']).ok === false);
check('validate bindings rejects non-string', validatePasteBindings(['kitty|<Control>v', 42]).ok === false);
check('validate bindings rejects non-array', validatePasteBindings(null).ok === false);
check('validate bindings rejects semicolon/control in class',
    validatePasteBindings(['kitty;x|<Control>v']).ok === false
    && validatePasteBindings(['kit\nty|<Control>v']).ok === false);
check('validate bindings rejects overlong class/accelerator',
    validatePasteBindings([`${'a'.repeat(129)}|<Control>v`]).ok === false
    && validatePasteBindings(['kitty|' + '<Control>'.repeat(20) + 'v']).ok === false);

if (failures > 0) {
    print(`[autopaste-test] FAIL (${failures})`);
    imports.system.exit(1);
}
print('[autopaste-test] PASS');
