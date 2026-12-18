// Run through check.sh on a private bus. The two resource imports stand in for Shell.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

function check(ok, message) {
    if (!ok)
        throw new Error(message);
}

function signals() {
    return {
        connect(name, fn) {
            check(!this[name], `Duplicate signal ${name}`);
            this[name] = fn;
            return name;
        },
        disconnect(name) {
            check(this[name], `Unknown signal ${name}`);
            delete this[name];
        },
    };
}

const mkWindow = (appId, wmClass) => ({
    _appId: appId,
    get_frame_rect: () => ({x: -720, y: 25, width: 640, height: 480}),
    is_fullscreen: () => false,
    get_gtk_application_id: () => appId,
    get_wm_class: () => wmClass,
    get_wm_class_instance: () => wmClass,
});

const winCode = mkWindow('code.desktop', 'Code');
const winSlack = mkWindow('com.slack.Slack.desktop', 'Slack');
let focused = winCode;
const display = {
    ...signals(),
    get_focus_window: () => focused,
};

const focusA = {id: 'focus-a'};
const focusB = {id: 'focus-b'};
const committed = [];
const inputMethod = {
    ...signals(),
    currentFocus: focusA,
    content_purpose: 0,
    content_hints: 0,
    _purpose: 0,
    _hints: 0,
    commit(text) {
        committed.push(text);
    },
};

const appFor = w => ({
    get_app_info: () => ({get_id: () => w._appId}),
});

globalThis.global = {
    Clutter: {
        InputContentPurpose: {NORMAL: 0, PASSWORD: 8, PIN: 9},
        InputContentHintFlags: {HIDDEN_TEXT: 64, SENSITIVE_DATA: 128},
    },
    Shell: {
        WindowTracker: {get_default: () => ({get_window_app: w => appFor(w)})},
    },
    sessionMode: {...signals(), isLocked: false, isGreeter: false},
    overview: {...signals(), visible: false},
    display,
    inputMethod,
    get_pointer: () => [11, 12, 0],
    workspace_manager: {get_active_workspace_index: () => 2},
};

Gio.resources_register(Gio.Resource.load(ARGV[0]));
const {default: GhostDesktop} = await import('./ghost-desktop@heka.dev/extension.js');
const extension = new GhostDesktop();
Gio._promisify(Gio.DBusConnection.prototype, 'call');

async function call(bus, method, types, ...args) {
    const parameters = args.length ? new GLib.Variant(types, args) : null;
    const reply = await bus.call(
        Gio.DBus.session.get_unique_name(),
        '/dev/heka/Ghost/Desktop',
        'dev.heka.Ghost.Desktop',
        method,
        parameters,
        null,
        Gio.DBusCallFlags.NONE,
        2000,
        null,
    );
    const unpacked = reply.deepUnpack();
    if (!unpacked.length)
        return null;
    return unpacked[0];
}

const readJson = async (method, bus = Gio.DBus.session) => JSON.parse(await call(bus, method, null));

const newConn = () => Gio.DBusConnection.new_for_address_sync(
    GLib.getenv('DBUS_SESSION_BUS_ADDRESS'),
    Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION | Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT,
    null,
    null,
);

extension.enable();

// 1. Where() keeps bubble placement contract + app_id/wm_class + text_input metadata.
inputMethod['cursor-location-changed'](null, {get_x: () => 1, get_y: () => 2, get_height: () => 18});
const where = await readJson('Where');
check(
    where.pointer[0] === 11 && where.pointer[1] === 12 &&
    where.overview === false &&
    where.caret.join(',') === '1,2,18' &&
    where.focus.join(',') === '-720,25,640,480' &&
    where.focus_fullscreen === false &&
    where.app_id === 'code.desktop' &&
    where.wm_class === 'Code' &&
    where.workspace === 2 &&
    where.text_input.sensitive === false,
    `Unexpected Where(): ${JSON.stringify(where)}`,
);

// 2. BeginDictation + CommitText commits full UTF-8 natively once.
const b1 = await readJson('BeginDictation');
check(
    b1.generation > 0 &&
    b1.app_id === 'code.desktop' &&
    b1.wm_class === 'Code' &&
    b1.has_text_input === true &&
    b1.sensitive === false &&
    b1.caret.join(',') === '1,2,18',
    `Unexpected BeginDictation: ${JSON.stringify(b1)}`,
);

// Another D-Bus sender cannot commit using our generation.
const other = newConn();
check(
    await call(other, 'CommitText', '(ts)', b1.generation, 'hijack') === false &&
    committed.length === 0,
    'Wrong sender was allowed to commit',
);

// Original sender commits UTF-8 (accents, emoji, em dash, CJK, newline).
const utf8 = 'Café — naïve 🚀 東京\nLine 2';
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b1.generation, utf8) === true &&
    committed.length === 1 &&
    committed[0] === utf8,
    'Native UTF-8 CommitText failed',
);

// One-shot: second commit for the same generation is rejected.
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b1.generation, 'again') === false &&
    committed.length === 1,
    'CommitText allowed replay of same generation',
);

// 3. Focus window change invalidates generation and clears caret.
const b2 = await readJson('BeginDictation');
focused = winSlack;
display['notify::focus-window']();
check(
    (await readJson('Where')).caret === null &&
    await call(Gio.DBus.session, 'CommitText', '(ts)', b2.generation, 'stale') === false,
    'Focus window change did not invalidate CommitText',
);

// 4. Input method focus switch (same window) invalidates CommitText.
const b3 = await readJson('BeginDictation');
inputMethod.currentFocus = focusB;
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b3.generation, 'wrong-field') === false,
    'Changing currentFocus did not invalidate CommitText',
);

// 5. CancelDictation invalidates active generation.
const b4 = await readJson('BeginDictation');
await call(Gio.DBus.session, 'CancelDictation', '(t)', b4.generation);
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b4.generation, 'after-cancel') === false,
    'CommitText succeeded after CancelDictation',
);

// 6. Sensitive / password / PIN / hidden-text / sensitive-data / overview / lock detection.
const sensitiveCases = [
    ['IBus PASSWORD', () => { inputMethod._purpose = 8; }],
    ['IBus PIN', () => { inputMethod._purpose = 9; }],
    ['Clutter PIN (Mutter 50.1 unmapped)', () => { inputMethod.content_purpose = 9; inputMethod._purpose = 0; }],
    ['Clutter PASSWORD', () => { inputMethod.content_purpose = 8; }],
    ['Clutter HIDDEN_TEXT', () => { inputMethod.content_hints = 64; }],
    ['Clutter SENSITIVE_DATA', () => { inputMethod.content_hints = 128; }],
    ['IBus PRIVATE', () => { inputMethod._hints = 2048; }],
    ['IBus HIDDEN_TEXT', () => { inputMethod._hints = 4096; }],
    ['Overview visible', () => { global.overview.visible = true; }],
    ['Session locked', () => { global.sessionMode.isLocked = true; }],
    ['Greeter', () => { global.sessionMode.isGreeter = true; }],
];
for (const [label, setup] of sensitiveCases) {
    inputMethod.content_purpose = 0;
    inputMethod.content_hints = 0;
    inputMethod._purpose = 0;
    inputMethod._hints = 0;
    global.overview.visible = false;
    global.sessionMode.isLocked = false;
    global.sessionMode.isGreeter = false;
    setup();
    const b = await readJson('BeginDictation');
    check(b.sensitive === true, `Expected sensitive=true for ${label}`);
    check(
        await call(Gio.DBus.session, 'CommitText', '(ts)', b.generation, 'secret') === false,
        `CommitText succeeded in sensitive state: ${label}`,
    );
}
// Reset to normal non-sensitive state.
inputMethod.content_purpose = 0;
inputMethod.content_hints = 0;
inputMethod._purpose = 0;
inputMethod._hints = 0;
global.overview.visible = false;
global.sessionMode.isLocked = false;
global.sessionMode.isGreeter = false;

// 7. Becoming sensitive / locking / overview mid-dictation blocks CommitText.
const b5 = await readJson('BeginDictation');
inputMethod.content_purpose = 9; // PIN
inputMethod['notify::content-purpose']();
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b5.generation, '1234') === false,
    'Becoming PIN mid-dictation did not block CommitText',
);
inputMethod.content_purpose = 0;

const b6 = await readJson('BeginDictation');
global.overview.visible = true;
global.overview.showing();
check(
    await call(Gio.DBus.session, 'CommitText', '(ts)', b6.generation, 'in-overview') === false,
    'Overview showing did not block CommitText',
);
global.overview.visible = false;

// 8. Clean disable releases all signals.
other.close_sync(null);
extension.disable();
check(
    !display['notify::focus-window'] &&
    !inputMethod['cursor-location-changed'] &&
    !inputMethod['notify::content-purpose'] &&
    !inputMethod['notify::content-hints'] &&
    !global.overview.showing &&
    !global.sessionMode.updated,
    'Leaked signal on disable',
);

print('GNOME dictation helper passed on the private bus');
