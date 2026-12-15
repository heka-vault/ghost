// Run through check.sh on a private bus. The two resource imports stand in for Shell.
import Gio from 'gi://Gio';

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

const workspace = {};
const window = seq => ({
    get_stable_sequence: () => seq,
    get_frame_rect: () => ({x: -720, y: 25, width: 640, height: 480}),
    get_monitor: () => 0,
    is_fullscreen: () => false,
    located_on_workspace: ws => ws === workspace,
    showing_on_its_workspace: () => true,
});
let focused = window(1);
let scale = 1;
const display = {
    ...signals(),
    get_focus_window: () => focused,
    get_n_monitors: () => 1,
    get_monitor_scale: () => scale,
    get_monitor_geometry: () => ({x: -1024, y: 0, width: 1024, height: 768}),
};
const inputMethod = {...signals(), currentFocus: true};
globalThis.global = {
    display,
    inputMethod,
    get_pointer: () => [11, 12, 0],
    workspace_manager: {get_active_workspace: () => workspace, get_active_workspace_index: () => 2},
};

Gio.resources_register(Gio.Resource.load(ARGV[0]));
const {default: GhostDesktop} = await import('./ghost-desktop@heka.dev/extension.js');
const extension = new GhostDesktop();
Gio._promisify(Gio.DBusConnection.prototype, 'call');
async function read(method = 'Snapshot') {
    const bus = Gio.DBus.session;
    // Address the exported object directly, independent of async bus name acquisition.
    const reply = await bus.call(bus.get_unique_name(), '/dev/heka/Ghost/Desktop',
        'dev.heka.Ghost.Desktop', method, null, null, Gio.DBusCallFlags.NONE, 2000, null);
    return JSON.parse(reply.deepUnpack()[0]);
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
focused = window(2);
display['notify::focus-window']();
const second = await read();
check(second.focus.handle !== first.focus.handle && second.session === first.session &&
    second.focus_generation > first.focus_generation && (await read('Where')).caret === null,
    'A same-position focus switch must invalidate the old target and caret');
scale = 1.5;
const moved = await read();
check(moved.monitors[0].scale === 1.5 && moved.focus.handle === second.focus.handle &&
    moved.focus_generation === second.focus_generation, 'Scale changed the window identity');
focused = null;
display['notify::focus-window']();
check((await read()).focus === null, 'Stale window after focus loss');

extension.disable();
check(!display['notify::focus-window'] && !inputMethod['cursor-location-changed'], 'Leaked signal');
focused = window(1);
extension.enable();
const fresh = await read();
check(fresh.session !== first.session && fresh.focus.handle !== first.focus.handle,
    'A handle survived re-enable');
extension.disable();
print('GNOME helper passed on the private bus');
