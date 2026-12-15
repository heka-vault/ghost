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
let movedTo, resizedTo, activated, launched;
const window = (seq, parent = null) => ({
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
    move_resize_frame(_user, ...rect) { resizedTo = rect; },
    get_stable_sequence: () => seq,
    get_frame_rect: () => ({x: -720, y: 25, width: 640, height: 480}),
    get_monitor: () => 0,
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
    get_monitor_geometry: () => ({x: -1024, y: 0, width: 1024, height: 768}),
};
const inputMethod = {...signals(), currentFocus: true};
const app = id => ({
    get_app_info: () => ({get_id: () => id, should_show: () => true}),
    activate() { launched = id; },
});
globalThis.global = {
    Meta: {WindowType: {NORMAL: 0, DIALOG: 3, MODAL_DIALOG: 4}},
    Shell: {
        WindowTracker: {get_default: () => ({get_window_app: () => app('editor.desktop')})},
        AppSystem: {get_default: () => ({
            lookup_app: id => id === 'missing.desktop' ? null : app(id),
        })},
    },
    layoutManager: signals(),
    sessionMode: {isLocked: false},
    overview: {hide() {}},
    activateWindow(w) { activated = w; },
    display,
    inputMethod,
    get_pointer: () => [11, 12, 0],
    workspace_manager: {...signals(), get_active_workspace: () => workspace, get_active_workspace_index: () => 2},
};

Gio.resources_register(Gio.Resource.load(ARGV[0]));
const {default: GhostDesktop} = await import('./ghost-desktop@heka.dev/extension.js');
const extension = new GhostDesktop();
Gio._promisify(Gio.DBusConnection.prototype, 'call');
async function read(method = 'Snapshot', ...args) {
    const parameters = args.length ? new GLib.Variant(method === 'Move' ? '(su)' : '(ss)', args) : null;
    const bus = Gio.DBus.session;
    // Address the exported object directly, independent of async bus name acquisition.
    const reply = await bus.call(bus.get_unique_name(), '/dev/heka/Ghost/Desktop',
        'dev.heka.Ghost.Desktop', method, parameters, null, Gio.DBusCallFlags.NONE, 2000, null);
    const [result] = reply.deepUnpack();
    return args.length ? result : JSON.parse(result);
}

extension.enable();
inputMethod['cursor-location-changed'](null, {get_x: () => 1, get_y: () => 2, get_height: () => 18});
check(JSON.stringify(await read('Where')) === JSON.stringify({
    pointer: [11, 12], caret: [1, 2, 18], focus: [-720, 25, 640, 480],
    focus_fullscreen: false, workspace: 2,
}), 'Legacy bubble placement changed');

const first = await read();
check(first.version === 1 && first.session && first.focus.handle && first.focus.showing &&
    first.focus.monitor === 0 && first.monitors[0].frame[0] === -1024 && first.workspace === 2,
    'Missing snapshot identity or geometry');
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
const view = await read('Windows');
check(view.windows.length === 2 && view.windows[1].focused &&
    view.windows[1].handle === second.focus.handle, 'Identical windows merged');
check(await read('Focus', view.revision, first.focus.handle) && activated === windows[0],
    'Activation did not use the requested handle');
check(await read('Tile', view.revision, 'right') && resizedTo.join() === '-512,30,512,738',
    'Tiling lost a pixel or ignored the negative origin');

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
check((await read()).focus === null, 'Stale window after focus loss');

extension.disable();
check(!display['notify::focus-window'] && !inputMethod['cursor-location-changed'] &&
    !global.layoutManager['monitors-changed'] && !global.workspace_manager['workspace-added'], 'Leaked signal');
focused = windows[0];
extension.enable();
const fresh = await read();
check(fresh.session !== first.session && fresh.focus.handle !== first.focus.handle,
    'A handle survived re-enable');
extension.disable();
print('GNOME helper passed on the private bus');
