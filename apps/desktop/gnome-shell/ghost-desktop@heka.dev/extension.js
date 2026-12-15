// Ghost's desktop helper (ADR 0059, docs/floating-room.md). Optional: the floating room works
// without it, but on GNOME's Wayland nothing outside the compositor can tell where the pointer
// is or which window has the focus, so "the other monitor" falls back to the non-primary one.
//
// Where() serves the floating bubble. Snapshot() adds window identity for desktop access
// (ADR 0082). Both report stage coordinates in logical pixels. See ../README.md.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const NAME = 'dev.heka.Ghost.Desktop';
const PATH = '/dev/heka/Ghost/Desktop';
const IFACE = `<node>
  <interface name="${NAME}">
    <method name="Where"><arg type="s" direction="out" name="json"/></method>
    <method name="Snapshot"><arg type="s" direction="out" name="json"/></method>
  </interface>
</node>`;

function frame(rect) {
    return rect ? [rect.x, rect.y, rect.width, rect.height] : null;
}

export default class GhostDesktop extends Extension {
    enable() {
        this._session = GLib.uuid_string_random();
        this._focusGeneration = 0;
        // The same geometry signal GNOME uses for its on-screen keyboard.
        // Forget the last position on focus change. Never request surrounding text.
        this._caret = null;
        this._cursorId = Main.inputMethod.connect('cursor-location-changed', (_im, rect) => {
            this._caret = [rect.get_x(), rect.get_y(), rect.get_height()].map(Math.round);
        });
        this._focusId = global.display.connect('notify::focus-window', () => {
            this._caret = null;
            this._focusGeneration++;
        });
        this._object = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._owner = Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE, null, null, null);
    }

    disable() {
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

    Snapshot() {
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
                handle: `${this._session}/${w.get_stable_sequence()}`,
                frame: frame(w.get_frame_rect()),
                monitor: monitors[monitor] ? monitor : null,
                fullscreen: w.is_fullscreen(),
                showing: active ? w.located_on_workspace(active) && w.showing_on_its_workspace() : null,
            };
        }
        return JSON.stringify({
            version: 1,
            session: this._session,
            focus_generation: this._focusGeneration,
            workspace: active ? workspaces.get_active_workspace_index() : null,
            monitors,
            focus,
        });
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
