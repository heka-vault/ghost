// Ghost's desktop helper (ADR 0059, docs/floating-room.md). Optional: the floating room works
// without it, but on GNOME's Wayland nothing outside the compositor can tell where the pointer
// is or which window has the focus, so "the other monitor" falls back to the non-primary one.
//
// Where() serves the floating bubble. Snapshot() adds window identity for desktop access
// (ADR 0082). Both report stage coordinates in logical pixels. See ../README.md.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import {Overlay, Status} from './overlay.js';

const NAME = 'dev.heka.Ghost.Desktop';
const PATH = '/dev/heka/Ghost/Desktop';
const IFACE = `<node>
  <interface name="${NAME}">
    <method name="Where"><arg type="s" direction="out" name="json"/></method>
    <method name="Snapshot"><arg type="s" direction="out" name="json"/></method>
    <method name="Windows"><arg type="s" direction="out" name="json"/></method>
    <method name="Anchor"><arg type="s" direction="out" name="json"/></method>
    <method name="ShowStatus">
      <arg type="s" name="text"/><arg type="b" direction="out" name="shown"/>
    </method>
    <method name="ShowOverlay">
      <arg type="s" name="revision"/><arg type="s" name="drawing"/>
      <arg type="u" direction="out" name="placed"/>
    </method>
    <method name="KeepOverlay">
      <arg type="s" name="revision"/><arg type="b" direction="out" name="kept"/>
    </method>
    <method name="Focus">
      <arg type="s" name="revision"/><arg type="s" name="handle"/>
      <arg type="b" direction="out" name="accepted"/>
    </method>
    <method name="Open">
      <arg type="s" name="revision"/><arg type="s" name="desktopId"/>
      <arg type="b" direction="out" name="accepted"/>
    </method>
    <method name="Tile">
      <arg type="s" name="revision"/><arg type="s" name="side"/>
      <arg type="b" direction="out" name="accepted"/>
    </method>
    <method name="Move">
      <arg type="s" name="revision"/><arg type="u" name="monitor"/>
      <arg type="b" direction="out" name="accepted"/>
    </method>
  </interface>
</node>`;

function frame(rect) {
    return rect ? [rect.x, rect.y, rect.width, rect.height] : null;
}

export default class GhostDesktop extends Extension {
    enable() {
        this._session = GLib.uuid_string_random();
        this._focusGeneration = 0;
        this._workspaceGeneration = 0;
        this._displayGeneration = 0;
        this._overlay = new Overlay();
        this._status = new Status();
        this._workspaceIds = ['active-workspace-changed', 'workspaces-reordered',
            'workspace-added', 'workspace-removed'].map(signal =>
            global.workspace_manager.connect(signal, () => {
                this._workspaceGeneration++;
                this._clear();
            }));
        this._displayId = Main.layoutManager.connect('monitors-changed', () => {
            this._displayGeneration++;
            this._clear();
        });
        // The same geometry signal GNOME uses for its on-screen keyboard.
        // Forget the last position on focus change. Never request surrounding text.
        this._caret = null;
        this._cursorId = Main.inputMethod.connect('cursor-location-changed', (_im, rect) => {
            this._caret = [rect.get_x(), rect.get_y(), rect.get_height()].map(Math.round);
        });
        this._focusId = global.display.connect('notify::focus-window', () => {
            this._caret = null;
            this._focusGeneration++;
            this._clear();
        });
        this._object = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._owner = Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE, null, null, null);
    }

    _clear() {
        this._overlay.clear();
        this._status.clear();
    }

    disable() {
        this._clear();
        for (const id of this._workspaceIds)
            global.workspace_manager.disconnect(id);
        Main.layoutManager.disconnect(this._displayId);
        Main.inputMethod.disconnect(this._cursorId);
        global.display.disconnect(this._focusId);
        this._caret = null;
        this._session = null;
        this._object?.unexport();
        this._object = null;
        if (this._owner)
            Gio.bus_unown_name(this._owner);
        this._owner = 0;
    }

    _handle(w) {
        return w ? `${this._session}/${w.get_stable_sequence()}` : null;
    }

    Snapshot() {
        return JSON.stringify(this._snapshot());
    }

    _snapshot() {
        const {display, workspace_manager: workspaces} = global;
        const active = workspaces.get_active_workspace();
        const monitors = [];
        for (let i = 0, n = display.get_n_monitors(); i < n; i++) {
            const scale = display.get_monitor_scale(i);
            monitors.push({
                frame: frame(display.get_monitor_geometry(i)),
                scale: scale > 0 ? scale : null,
            });
        }

        const w = display.get_focus_window();
        let focus = null;
        if (w) {
            // Mutter assigns a stable sequence per window. Scope it to this enable cycle
            // so no window references need to be retained or watched for destruction.
            const monitor = w.get_monitor();
            focus = {
                handle: this._handle(w),
                frame: frame(w.get_frame_rect()),
                monitor: monitors[monitor] ? monitor : null,
                fullscreen: w.is_fullscreen(),
                showing: active ? w.located_on_workspace(active) && w.showing_on_its_workspace() : null,
            };
        }
        return {
            version: 1,
            session: this._session,
            focus_generation: this._focusGeneration,
            workspace: active ? workspaces.get_active_workspace_index() : null,
            monitors,
            focus,
        };
    }

    // One place per root window. Never activate the parent behind a dialog.
    // A single transient chain has one destination. Siblings need clarification.
    _windows() {
        if (!this._session || Main.sessionMode.isLocked || Main.sessionMode.isGreeter)
            return null;
        const all = global.display.list_all_windows();
        if (all.length > 128)
            return null; // A partial list could omit a modal or duplicate app.
        const snapshot = this._snapshot();
        const focused = global.display.get_focus_window();
        const tracker = Shell.WindowTracker.get_default();
        const groups = new Map();
        const parents = new Set();
        for (const w of all) {
            const type = w.get_window_type();
            if (w.is_override_redirect() || ![Meta.WindowType.NORMAL, Meta.WindowType.DIALOG,
                Meta.WindowType.MODAL_DIALOG].includes(type))
                continue;
            const root = w.find_root_ancestor();
            if (!root || (root.is_skip_taskbar() && root !== focused && w !== focused))
                continue;
            if (!groups.has(root))
                groups.set(root, []);
            groups.get(root).push(w);
            parents.add(w.get_transient_for());
        }

        const targets = new Map();
        const windows = [];
        for (const [root, members] of groups) {
            const leaves = members.filter(w => !parents.has(w));
            const target = leaves.length === 1 ? leaves[0] : null;
            const handle = this._handle(root);
            targets.set(handle, target);
            windows.push({
                handle,
                target: this._handle(target),
                app_id: tracker.get_window_app(root)?.get_app_info()?.get_id() ?? null,
                workspace: root.get_workspace()?.index() ?? null,
                focused: members.includes(focused),
                dialog: members.length > 1 || root.get_window_type() !== Meta.WindowType.NORMAL,
            });
        }
        windows.sort((a, b) => a.handle < b.handle ? -1 : 1);
        const view = {
            ...snapshot,
            workspace_generation: this._workspaceGeneration,
            display_generation: this._displayGeneration,
            work_area: snapshot.focus?.monitor != null
                ? frame(focused.get_work_area_current_monitor()) : null,
            windows,
        };
        // Rebuild in the same Shell turn as each request. Bind even a monitor
        // index or a launch to the exact desktop that the worker inspected.
        view.revision = GLib.compute_checksum_for_string(GLib.ChecksumType.SHA256,
            JSON.stringify(view), -1);
        // Capture must also detect a mark that appeared and disappeared
        // between frames. Painting must never invalidate its own anchor.
        view.overlay_generation = this._overlay.generation + this._status.generation;
        view.overlay_visible = this._overlay.visible || this._status.visible;
        return {view, targets};
    }

    Windows() {
        return JSON.stringify(this._windows()?.view ?? null);
    }

    _anchor() {
        if (Main.overview.visible)
            return null;
        const view = this._windows()?.view;
        const focus = view?.focus;
        const w = global.display.get_focus_window();
        if (!w || !focus?.showing || !focus.frame || focus.monitor == null ||
            !view.monitors[focus.monitor]?.scale ||
            !view.windows.some(place => place.focused && place.target === focus.handle))
            return null;
        const pid = w.get_pid();
        if (!(pid > 0))
            return null;
        return {version: 1, revision: view.revision, pid, frame: focus.frame};
    }

    Anchor() {
        return JSON.stringify(this._anchor());
    }

    ShowStatusAsync([text], invocation) {
        const shown = this._status.show(invocation.get_sender(), text);
        invocation.return_value(new GLib.Variant('(b)', [shown]));
    }

    ShowOverlayAsync([revision, drawing], invocation) {
        const anchor = this._anchor();
        let placed = 0;
        if (anchor?.revision === revision)
            placed = this._overlay.show(invocation.get_sender(), anchor, drawing);
        invocation.return_value(new GLib.Variant('(u)', [placed]));
    }

    KeepOverlayAsync([revision], invocation) {
        const kept = this._overlay.keep(invocation.get_sender(), revision, this._anchor());
        invocation.return_value(new GLib.Variant('(b)', [kept]));
    }

    Focus(revision, handle) {
        const state = this._windows();
        const target = state?.targets.get(handle);
        if (!target || state.view.revision !== revision || !target.get_workspace())
            return false;
        Main.activateWindow(target);
        return true;
    }

    Open(revision, desktopId) {
        if (!/^[A-Za-z0-9_][A-Za-z0-9_.-]{0,246}\.desktop$/.test(desktopId))
            return false;
        const view = this._windows()?.view;
        if (view?.revision !== revision || view.windows.some(w => w.app_id === desktopId))
            return false;
        const app = Shell.AppSystem.get_default().lookup_app(desktopId);
        const info = app?.get_app_info();
        if (info?.get_id() !== desktopId || !info.should_show())
            return false;
        app.activate();
        Main.overview.hide();
        return true;
    }

    _layout(revision) {
        const view = this._windows()?.view;
        const place = view?.windows.find(w => w.focused);
        if (view?.revision !== revision || !place || place.dialog ||
            !view.focus?.showing || view.focus.fullscreen || view.focus.monitor == null)
            return null;
        const w = global.display.get_focus_window();
        return w.allows_move() ? w : null;
    }

    Tile(revision, side) {
        const w = this._layout(revision);
        // Restoring a maximized Wayland window and tiling in the same turn
        // can leave it centered. Don't make a partial change or queue a retry.
        if (!w || !w.allows_resize() || !['left', 'right'].includes(side))
            return false;
        const area = w.get_work_area_current_monitor();
        if (!area || area.width < 2 || area.height <= 0)
            return false;
        const half = Math.floor(area.width / 2);
        const left = side === 'left';
        w.move_resize_frame(true, left ? area.x : area.x + half, area.y,
            left ? half : area.width - half, area.height);
        return true;
    }

    Move(revision, monitor) {
        const w = this._layout(revision);
        if (!w || monitor >= global.display.get_n_monitors())
            return false;
        w.move_to_monitor(monitor);
        return true;
    }

    Where() {
        const [x, y] = global.get_pointer();
        const w = global.display.get_focus_window();
        let focus = null;
        let fullscreen = false;
        if (w) {
            const r = w.get_frame_rect();
            focus = [r.x, r.y, r.width, r.height];
            fullscreen = w.is_fullscreen();
        }
        return JSON.stringify({
            pointer: [x, y],
            caret: Main.inputMethod.currentFocus ? this._caret : null,
            focus,
            focus_fullscreen: fullscreen,
            workspace: global.workspace_manager.get_active_workspace_index(),
        });
    }
}
