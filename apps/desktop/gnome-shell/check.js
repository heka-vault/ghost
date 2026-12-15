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

const workspace = {index: () => 2};
let monitorCount = 2;
let movedTo, resizedTo, activated, launched, switchedTo, workspaceOf, shots = 0;
let left = -720;
const window = (seq, parent = null) => ({
    ...signals(),
    get_pid: () => 42,
    get_window_type: () => parent ? 4 : 0,
    is_skip_taskbar: () => false,
    is_override_redirect: () => false,
    get_transient_for: () => parent,
    find_root_ancestor() { return parent?.find_root_ancestor() ?? this; },
    get_workspace: () => workspace,
    get_work_area_current_monitor: () => ({x: -1023, y: 30, width: 1023, height: 738}),
    allows_move: () => true,
    allows_resize: () => true,
    move_to_monitor(index) { movedTo = index; },
    change_workspace_by_index(index) { workspaceOf = index; },
    move_resize_frame(_user, ...rect) { resizedTo = rect; },
    get_stable_sequence: () => seq,
    get_frame_rect: () => ({x: left, y: 25, width: 640, height: 480}),
    get_monitor: () => left < 0 ? 0 : 1,
    is_fullscreen: () => false,
    located_on_workspace: ws => ws === workspace,
    showing_on_its_workspace: () => true,
});
const windows = [window(1), window(2)];
let focused = windows[0];
let scale = 1;
const display = {
    ...signals(),
    get_focus_window: () => focused,
    list_all_windows: () => windows,
    get_n_monitors: () => monitorCount,
    get_monitor_scale: () => scale,
    get_monitor_geometry: i => ({x: (i - 1) * 1024, y: 0, width: 1024, height: 768}),
};
const inputMethod = {...signals(), currentFocus: true, _purpose: 8, _hints: 2048};
const app = id => ({
    get_app_info: () => ({get_id: () => id, should_show: () => true}),
    activate() { launched = id; },
});
const actors = new Set();
class Actor {
    constructor(props) {
        Object.assign(this, props);
        this.clutter_text = {reactive: true};
    }
    get_preferred_height() { return [0, 112]; }
    get_preferred_size() { return [0, 0, 40, 36]; }
    set_position(x, y) { Object.assign(this, {x, y}); }
    set_size(width, height) { Object.assign(this, {width, height}); }
    connect(name, fn) { check(name === 'destroy', 'Unexpected actor event'); this.onDestroy = fn; }
    destroy() { check(actors.delete(this), 'Destroyed twice'); this.onDestroy(); }
}
globalThis.global = {
    St: {Label: Actor, Widget: Actor},
    Clutter: {EventType: {SCROLL: 1}, EVENT_PROPAGATE: false},
    stage: signals(),
    uiGroup: {
        add_child(actor) { actors.add(actor); },
        set_child_below_sibling() {},
    },
    Meta: {WindowType: {NORMAL: 0, DIALOG: 3, MODAL_DIALOG: 4}},
    Shell: {
        WindowTracker: {get_default: () => ({get_window_app: () => app('editor.desktop')})},
        AppSystem: {get_default: () => ({
            lookup_app: id => id === 'missing.desktop' ? null : app(id),
        })},
        // Writes a PNG signature, as the real one writes the image.
        Screenshot: class {
            _write(stream, cb) {
                shots++;
                stream.write_all(new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), null);
                cb(this, null);
            }
            screenshot(_cursor, stream, cb) { this._write(stream, cb); }
            screenshot_window(_frame, _cursor, stream, cb) { this._write(stream, cb); }
            screenshot_area(_x, _y, _w, _h, stream, cb) { this._write(stream, cb); }
            screenshot_finish() { return true; }
            screenshot_window_finish() { return true; }
            screenshot_area_finish() { return true; }
        },
    },
    layoutManager: {...signals(), monitors: [0, 1].map(display.get_monitor_geometry)},
    sessionMode: {...signals(), isLocked: false},
    overview: {...signals(), visible: false, hide() {}},
    activateWindow(w) { activated = w; },
    display,
    inputMethod,
    get_pointer: () => [11, 12, 0],
    get_current_time: () => 7,
    workspace_manager: {...signals(), get_active_workspace: () => workspace, get_active_workspace_index: () => 2,
        get_n_workspaces: () => 4,
        get_workspace_by_index: i => ({activate(time) { switchedTo = [i, time]; }})},
};

Gio.resources_register(Gio.Resource.load(ARGV[0]));
const {default: GhostDesktop} = await import('./ghost-desktop@heka.dev/extension.js');
const extension = new GhostDesktop();
Gio._promisify(Gio.DBusConnection.prototype, 'call');
async function read(method = 'Snapshot', ...args) {
    return call(Gio.DBus.session, method, ...args);
}
async function call(bus, method, ...args) {
    const types = {Move: '(su)', KeepOverlay: '(s)', ShowStatus: '(s)', SwitchWorkspace: '(su)',
        MoveToWorkspace: '(su)', Screenshot: '(ss(iiii)s)'};
    const parameters = args.length ? new GLib.Variant(types[method] ?? '(ss)', args) : null;
    // Address the exported object directly, independent of async bus name acquisition.
    const reply = await bus.call(Gio.DBus.session.get_unique_name(), '/dev/heka/Ghost/Desktop',
        'dev.heka.Ghost.Desktop', method, parameters, null, Gio.DBusCallFlags.NONE, 2000, null);
    const [result] = reply.deepUnpack();
    return args.length ? result : JSON.parse(result);
}

extension.enable();
inputMethod['cursor-location-changed'](null, {get_x: () => 1, get_y: () => 2, get_height: () => 18});
check(JSON.stringify(await read('Where')) === JSON.stringify({
    pointer: [11, 12], overview: false, caret: [1, 2, 18],
    text_input: {purpose: 8, hints: 2048}, focus: [-720, 25, 640, 480],
    focus_fullscreen: false, workspace: 2,
}), 'Legacy bubble placement changed');

const first = await read();
check(first.version === 1 && first.session && first.focus.handle && first.focus.showing &&
    first.focus.monitor === 0 && first.monitors[0].frame[0] === -1024 && first.workspace === 2,
    'Missing snapshot identity or geometry');
global.overview.visible = true;
check((await read()).focus.showing === false && (await read('Where')).overview === true,
    'A window drawn as an overview thumbnail must not be showing at its frame');
global.overview.visible = false;
focused = windows[1];
display['notify::focus-window']();
const second = await read();
check(second.focus.handle !== first.focus.handle && second.session === first.session &&
    second.focus_generation > first.focus_generation && (await read('Where')).caret === null,
    'A same-position focus switch must invalidate the old target and caret');
scale = 1.5;
const moved = await read();
check(moved.monitors[0].scale === 1.5 && moved.focus.handle === second.focus.handle &&
    moved.focus_generation === second.focus_generation, 'Scale changed the window identity');
const mark = (number, dx, y) => ({
    number, rect: [left + dx, y, 120, 36], highlight: number === '7', pin: false,
});
const drawing = () => ({size: 28, marks: [mark('7', 0, 40), mark('9', 30, 40)]});
const show = async (data = drawing(), bus = Gio.DBus.session) =>
    call(bus, 'ShowOverlay', (await read('Anchor')).revision, JSON.stringify(data));
const labels = () => [...actors].filter(a => a.text);
const firstAnchor = await read('Anchor');
const bare = await read('Windows');
check(firstAnchor.pid === 42 && firstAnchor.frame[0] === -720 && await show() === 3,
    'Failed to draw numbered choices');
const marked = await read('Windows');
check(!bare.overlay_visible && marked.overlay_visible &&
    marked.overlay_generation > bare.overlay_generation && bare.revision === marked.revision,
    'Painting must be visible to capture without retiring the target');
const [a, b] = labels();
check(a.text === '7' && b.text === '9' && (a.x + a.width <= b.x || a.y + a.height <= b.y) &&
    a.style.includes('28px') &&
    actors.size === 3, 'Missing highlight, wrong numbers or overlapping labels');
check([...actors].every(actor => !actor.reactive && !actor.can_focus &&
    (!actor.text || !actor.clutter_text.reactive)) && focused === windows[1] && !activated &&
    (await read()).focus_generation === second.focus_generation, 'Stole focus or intercepted input');
check(await read('KeepOverlay', firstAnchor.revision), 'Cannot renew a current drawing');
check(global.stage['captured-event'](null, {type: () => 0}) === false && actors.size === 3 &&
    global.stage['captured-event'](null, {type: () => 1}) === false && !actors.size,
    'Captured input or kept marks after scrolling');
const cleared = await read('Windows');
check(!cleared.overlay_visible && cleared.overlay_generation > marked.overlay_generation,
    'Missed a transient overlay');
check(await show() === 3, 'Cannot redraw');
left = 80;
focused['position-changed']();
check(!actors.size && !await read('ShowOverlay', firstAnchor.revision, JSON.stringify(drawing())),
    'Accepted stale anchor after move');
check(await show() === 3 && labels()[0].x === 80, 'Failed to follow target to second display');
left = -720;
focused['position-changed']();
for (const [obj, signal] of [
    [focused, 'size-changed'], [global.overview, 'showing'], [global.sessionMode, 'updated'],
    [display, 'notify::focus-window'], [global.layoutManager, 'monitors-changed'],
    [global.workspace_manager, 'active-workspace-changed'],
]) {
    check(await show() === 3, `Cannot show before ${signal}`);
    obj[signal]();
    check(!actors.size && !global.stage['captured-event'] && !focused['position-changed'],
        `Stale actors or signals after ${signal}`);
}
for (const data of [
    null, {size: 200, marks: drawing().marks}, {size: 22, marks: [mark('0', 20, 80)]},
    {size: 22, marks: [mark('a', 20, 80)]}, {size: 22, marks: [mark('1', -10, 80)]},
    {size: 22, marks: [mark('1', 0, 80), mark('1', 40, 80)]},
    {size: 22, marks: Array.from({length: 7}, (_, i) => mark(String(i + 1), 0, 40))},
]) {
    check(!await show(data) && !actors.size, `Accepted malformed drawing ${JSON.stringify(data)}`);
}
const packed = {size: 22, marks: ['1', '2', '3', '4', '5'].map(n => mark(n, 0, 25))};
check(await show(packed) === 15 && labels().length === 4, 'Crowded labels must be omitted');
const connection = () => Gio.DBusConnection.new_for_address_sync(GLib.getenv('DBUS_SESSION_BUS_ADDRESS'),
    Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION | Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT,
    null, null);
const other = connection();
check(!await call(other, 'KeepOverlay', (await read('Anchor')).revision),
    'Another worker renewed a stale lease');
check(await show(drawing(), other) === 3, 'Independent owner cannot draw');
async function checkOwnerDeath(owner, message) {
    owner.close_sync(null);
    for (let i = 0; actors.size && i < 50; i++)
        await new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 5, () => {
            resolve();
            return GLib.SOURCE_REMOVE;
        }));
    check(!actors.size, message);
}
await checkOwnerDeath(other, 'Leaked drawing on worker death');
const literal = '<b>Meet Thursday</b>';
check(await read('ShowStatus', literal), 'Cannot show enlarged status');
check((await read('Windows')).overlay_visible, 'Capture missed reader status');
const [status] = labels();
check(status.text === literal && status.style.includes('32px') && status.clutter_text.line_wrap &&
    !status.reactive && !status.can_focus && !status.clutter_text.reactive &&
    status.x >= -1024 && status.x + status.width <= 0, 'Invalid status text, input or placement');
check(await read('ShowStatus', 'Replacement') && labels().length === 1 &&
    labels()[0].text === 'Replacement', 'Stacked status announcements');
global.sessionMode.isLocked = true;
global.sessionMode.updated();
check(!actors.size && !await read('ShowStatus', 'private'), 'Exposed status while locked');
global.sessionMode.isLocked = false;
for (const invalid of ['', ' ', 'a'.repeat(129)])
    check(!await read('ShowStatus', invalid) && !actors.size, 'Accepted invalid status');
check(await read('ShowStatus', 'Reading'), 'Cannot show after unlock');
display['notify::focus-window']();
check(!actors.size, 'Leaked status to a new window');
const reader = connection();
check(await call(reader, 'ShowStatus', 'Temporary'), 'Cannot lease status');
await checkOwnerDeath(reader, 'Leaked text on reader death');
check(await show() === 3, 'Cannot show before scale change');
const beforeScale = await read('Anchor');
scale = 2;
check(!await read('KeepOverlay', beforeScale.revision) &&
    !actors.size, 'Kept an old drawing after scale changed');
global.layoutManager['monitors-changed']();
scale = 1.5;
const view = await read('Windows');
check(view.windows.length === 2 && view.windows[1].focused &&
    view.windows[1].handle === second.focus.handle, 'Identical windows merged');
check(await read('Focus', view.revision, first.focus.handle) && activated === windows[0],
    'Activation did not use the requested handle');
check(await read('Tile', view.revision, 'right') && resizedTo.join() === '-512,30,512,738',
    'Tiling lost a pixel or ignored the negative origin');

// Workspaces: one change against the revision the worker saw, in range.
check(view.workspace_count === 4, 'Missing workspace count');
for (const [revision, index] of [['stale', 1], [view.revision, 4], [view.revision, 2]])
    check(!await read('SwitchWorkspace', revision, index) && switchedTo === undefined,
        `Switched for ${revision} ${index}`);
check(await read('SwitchWorkspace', view.revision, 0) && switchedTo.join() === '0,7',
    'Did not switch to the requested workspace');
for (const [revision, index] of [['stale', 1], [view.revision, 9], [view.revision, 2]])
    check(!await read('MoveToWorkspace', revision, index) && workspaceOf === undefined,
        `Moved a window for ${revision} ${index}`);
check(await read('MoveToWorkspace', view.revision, 3) && workspaceOf === 3,
    'Did not move the focused window');

// Screenshots: a new PNG under home, never an overwrite, a link, a stale
// revision, a mismatched window or an area that crosses monitors.
const pictures = `${GLib.get_home_dir()}/Pictures`;
GLib.mkdir_with_parents(pictures, 0o700);
const shot = name => `${pictures}/${name}.png`;
const focusFrame = (await read()).focus.frame;
const [fx, fy, fw, fh] = focusFrame;
check(await read('Screenshot', view.revision, 'window', [fx, fy, fw, fh], shot('window')) &&
    GLib.file_get_contents(shot('window'))[1].length === 8, 'Window screenshot not saved');
check(await read('Screenshot', view.revision, 'area', [-1000, 10, 200, 100], shot('area')) &&
    await read('Screenshot', view.revision, 'desktop', [0, 0, 0, 0], shot('desktop')) && shots === 3,
    'Area or desktop screenshot not saved');
const linked = `${GLib.get_home_dir()}/linked`;
Gio.File.new_for_path(linked).make_symbolic_link(pictures, null);
for (const [revision, kind, rect, path] of [
    [view.revision, 'window', [fx, fy, fw, fh], shot('window')],
    ['stale', 'desktop', [0, 0, 0, 0], shot('stale')],
    [view.revision, 'window', [fx + 1, fy, fw, fh], shot('moved')],
    [view.revision, 'area', [-100, 10, 200, 100], shot('across')],
    [view.revision, 'area', [0, 0, 0, 0], shot('empty')],
    [view.revision, 'clipboard', [0, 0, 0, 0], shot('kind')],
    [view.revision, 'desktop', [0, 0, 0, 0], '/tmp/outside.png'],
    [view.revision, 'desktop', [0, 0, 0, 0], `${pictures}/../escape.png`],
    [view.revision, 'desktop', [0, 0, 0, 0], `${pictures}/missing/dir.png`],
    [view.revision, 'desktop', [0, 0, 0, 0], `${pictures}/not-png.jpg`],
    [view.revision, 'desktop', [0, 0, 0, 0], `${linked}/through-a-link.png`],
])
    check(!await read('Screenshot', revision, kind, rect, path) && shots === 3,
        `Saved a screenshot it must refuse: ${kind} ${path}`);
global.sessionMode.isLocked = true;
check(!await read('Screenshot', view.revision, 'desktop', [0, 0, 0, 0], shot('locked')) &&
    !GLib.file_test(shot('locked'), GLib.FileTest.EXISTS), 'Captured a locked screen');
global.sessionMode.isLocked = false;

focused.allows_resize = () => false;
check(!await read('Tile', view.revision, 'left') && resizedTo.join() === '-512,30,512,738',
    'Attempted to resize a fixed or maximized window');
focused.allows_resize = () => true;
global.workspace_manager['active-workspace-changed']();
check(!await read('Move', view.revision, 1), 'Old workspace revision accepted');
const current = await read('Windows');
monitorCount = 1;
global.layoutManager['monitors-changed']();
check(!await read('Move', current.revision, 0) &&
    !await read('Move', (await read('Windows')).revision, 1) && movedTo === undefined,
    'Moved after monitor removal');

const beforeDialog = await read('Windows');
const dialog = window(3, windows[0]);
windows.push(dialog);
check(!await read('Focus', beforeDialog.revision, first.focus.handle), 'Missed new modal');
const modal = await read('Windows');
check(modal.windows.length === 2 && modal.windows[0].dialog &&
    await read('Focus', modal.revision, first.focus.handle) && activated === dialog,
    'Activated behind a dialog');
focused = dialog;
display['notify::focus-window']();
const active = await read('Windows');
check(!await read('Tile', active.revision, 'left') && !await read('Move', active.revision, 0),
    'Changed layout under a dialog');
windows.push(window(4, windows[0]));
const siblings = await read('Windows');
check(!await read('Focus', siblings.revision, first.focus.handle), 'Guessed between dialogs');

for (const id of ['editor.desktop', 'missing.desktop', 'sh -c bad', '/tmp/file.desktop', ';.desktop'])
    check(!await read('Open', siblings.revision, id) && !launched, `Unexpected launch: ${id}`);
check(await read('Open', siblings.revision, 'test.desktop') && launched === 'test.desktop',
    'Did not activate exact desktop entry');
global.sessionMode.isLocked = true;
check(await read('Windows') === null && !await read('Open', siblings.revision, 'test.desktop'),
    'Accepted navigation during lock');
global.sessionMode.isLocked = false;

focused = null;
display['notify::focus-window']();
check((await read()).focus === null && (await read('Anchor')) === null,
    'Stale window after focus loss');

extension.disable();
check(!display['notify::focus-window'] && !inputMethod['cursor-location-changed'] &&
    !global.layoutManager['monitors-changed'] && !global.workspace_manager['workspace-added'], 'Leaked signal');
focused = windows[0];
windows.splice(2);
extension.enable();
const fresh = await read();
check(fresh.session !== first.session && fresh.focus.handle !== first.focus.handle,
    'A handle survived re-enable');
check(await show() === 3, 'Cannot draw before disable');
for (const actor of [...actors])
    actor.destroy(); // Shell may tear down uiGroup before disabling the extension.
extension.disable();
check(!actors.size && !global.stage['captured-event'], 'Leaked actors on disable');
print('GNOME helper passed on the private bus');
