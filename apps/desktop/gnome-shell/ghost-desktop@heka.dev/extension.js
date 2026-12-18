// Ghost's dictation desktop helper (ADR 0059, ADR 0077). Optional: Ghost works without it,
// falling back to RemoteDesktop typing and non-primary monitor placement.
//
// Exports a narrow dictation-only D-Bus interface on the session bus:
// - Where(): caret/pointer/focused window geometry, app_id/wm_class, workspace, and text-input metadata.
// - BeginDictation(): returns focus generation, focused app_id/wm_class, text-input readiness,
//   sensitive/password detection, and caret geometry; binds a sender-scoped lease.
// - CommitText(generation, text): validates sender, unlocked/non-overview shell, matching generation,
//   unchanged focus, and non-sensitive field, then commits UTF-8 text via Main.inputMethod.commit().
// - CancelDictation(generation): invalidates the caller's active dictation generation.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const NAME = 'dev.heka.Ghost.Desktop';
const PATH = '/dev/heka/Ghost/Desktop';
const MAX_COMMIT_BYTES = 65536;

// Clutter and IBus input purpose/hint constants.
// GNOME Shell 50.1's misc/inputMethod.js does not map Clutter.InputContentPurpose.PIN into
// im._purpose, so we check BOTH Clutter properties (contentPurpose/contentHints) AND IBus
// internal fields (_purpose/_hints) plus hidden-text / sensitive-data hints.
const CLUTTER_PASSWORD = Clutter?.InputContentPurpose?.PASSWORD ?? 8;
const CLUTTER_PIN = Clutter?.InputContentPurpose?.PIN ?? 9;
const CLUTTER_HIDDEN_TEXT = Clutter?.InputContentHintFlags?.HIDDEN_TEXT ?? (1 << 6);
const CLUTTER_SENSITIVE_DATA = Clutter?.InputContentHintFlags?.SENSITIVE_DATA ?? (1 << 7);

const IBUS_PASSWORD = 8;
const IBUS_PIN = 9;
const IBUS_PRIVATE = 2048; // 1 << 11 (mapped from Clutter.SENSITIVE_DATA)
const IBUS_HIDDEN_TEXT = 4096; // 1 << 12 (mapped from Clutter.HIDDEN_TEXT)

const IFACE = `<node>
  <interface name="${NAME}">
    <method name="Where">
      <arg type="s" direction="out" name="json"/>
    </method>
    <method name="BeginDictation">
      <arg type="s" direction="out" name="json"/>
    </method>
    <method name="CommitText">
      <arg type="t" name="generation"/>
      <arg type="s" name="text"/>
      <arg type="b" direction="out" name="committed"/>
    </method>
    <method name="CancelDictation">
      <arg type="t" name="generation"/>
    </method>
  </interface>
</node>`;

export default class GhostDesktop extends Extension {
    enable() {
        this._generation = 1;
        this._caret = null;
        this._active = null;
        this._senderWatch = 0;
        this._signals = [];

        // The same geometry signal GNOME uses for its on-screen keyboard.
        // Forget the last position on focus change. Never request surrounding text.
        this._connect(Main.inputMethod, 'cursor-location-changed', (_im, rect) => {
            this._caret = [rect.get_x(), rect.get_y(), rect.get_height()].map(Math.round);
        });
        this._connect(global.display, 'notify::focus-window', () => {
            this._caret = null;
            this._bumpGeneration();
        });
        // Increment generation on input-method focus/content-type/reset transitions.
        for (const sig of [
            'notify::content-purpose',
            'notify::content-hints',
            'input-panel-state',
            'notify::can-show-preedit',
        ])
            this._tryConnect(Main.inputMethod, sig, () => this._bumpGeneration());

        this._tryConnect(Main.overview, 'showing', () => this._bumpGeneration());
        this._tryConnect(Main.overview, 'hiding', () => this._bumpGeneration());
        this._tryConnect(Main.sessionMode, 'updated', () => this._bumpGeneration());

        this._object = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._owner = Gio.bus_own_name(
            Gio.BusType.SESSION,
            NAME,
            Gio.BusNameOwnerFlags.NONE,
            null,
            null,
            null,
        );
    }

    disable() {
        this._clearActive();
        for (const [obj, id] of this._signals) {
            try {
                obj.disconnect(id);
            } catch {}
        }
        this._signals = [];
        this._caret = null;
        this._object?.unexport();
        this._object = null;
        if (this._owner)
            Gio.bus_unown_name(this._owner);
        this._owner = 0;
    }

    _connect(obj, signal, fn) {
        const id = obj.connect(signal, fn);
        this._signals.push([obj, id]);
    }

    _tryConnect(obj, signal, fn) {
        if (!obj || typeof obj.connect !== 'function')
            return;
        try {
            const id = obj.connect(signal, fn);
            this._signals.push([obj, id]);
        } catch {}
    }

    _bumpGeneration() {
        this._generation++;
        this._clearActive();
    }

    _clearActive() {
        this._active = null;
        if (this._senderWatch) {
            Gio.bus_unwatch_name(this._senderWatch);
            this._senderWatch = 0;
        }
    }

    _watchSender(sender) {
        if (this._senderWatch) {
            Gio.bus_unwatch_name(this._senderWatch);
            this._senderWatch = 0;
        }
        if (!sender)
            return;
        this._senderWatch = Gio.bus_watch_name_on_connection(
            Gio.DBus.session,
            sender,
            Gio.BusNameWatcherFlags.NONE,
            null,
            () => {
                if (this._active?.sender === sender)
                    this._clearActive();
            },
        );
    }

    _isLockedOrOverview() {
        return Boolean(
            Main.sessionMode?.isLocked ||
            Main.sessionMode?.isGreeter ||
            Main.overview?.visible,
        );
    }

    _isSensitive(im) {
        if (this._isLockedOrOverview())
            return true;
        if (!im?.currentFocus)
            return false;

        // Raw Clutter properties (includes PIN even where GNOME 50.1 IBus mapping omits it).
        const clutterPurpose = im.content_purpose ?? im.contentPurpose;
        if (clutterPurpose === CLUTTER_PASSWORD || clutterPurpose === CLUTTER_PIN)
            return true;

        const clutterHints = im.content_hints ?? im.contentHints;
        if (
            typeof clutterHints === 'number' &&
            (clutterHints & (CLUTTER_HIDDEN_TEXT | CLUTTER_SENSITIVE_DATA)) !== 0
        )
            return true;

        // IBus-numbered fields kept on Main.inputMethod.
        const ibusPurpose = im._purpose;
        if (ibusPurpose === IBUS_PASSWORD || ibusPurpose === IBUS_PIN)
            return true;

        const ibusHints = im._hints;
        if (
            typeof ibusHints === 'number' &&
            (ibusHints & (IBUS_PRIVATE | IBUS_HIDDEN_TEXT)) !== 0
        )
            return true;

        return false;
    }

    _appIdentity(w) {
        if (!w)
            return {app_id: null, wm_class: null};
        let appId = null;
        try {
            const tracker = Shell.WindowTracker.get_default();
            appId = tracker.get_window_app(w)?.get_app_info()?.get_id() ?? null;
        } catch {}
        if (!appId && typeof w.get_gtk_application_id === 'function')
            appId = w.get_gtk_application_id() ?? null;

        let wmClass = null;
        if (typeof w.get_wm_class === 'function')
            wmClass = w.get_wm_class() ?? null;
        if (!wmClass && typeof w.get_wm_class_instance === 'function')
            wmClass = w.get_wm_class_instance() ?? null;

        return {app_id: appId, wm_class: wmClass};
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
        const {app_id, wm_class} = this._appIdentity(w);
        const im = Main.inputMethod;
        return JSON.stringify({
            pointer: [x, y],
            overview: Boolean(Main.overview?.visible),
            caret: im?.currentFocus ? this._caret : null,
            text_input: im?.currentFocus
                ? {
                    purpose: im._purpose ?? im.content_purpose ?? im.contentPurpose ?? null,
                    hints: im._hints ?? im.content_hints ?? im.contentHints ?? null,
                    sensitive: this._isSensitive(im),
                }
                : null,
            focus,
            focus_fullscreen: fullscreen,
            app_id,
            wm_class,
            workspace: global.workspace_manager.get_active_workspace_index(),
        });
    }

    BeginDictationAsync(_params, invocation) {
        const sender = invocation.get_sender();
        const w = global.display.get_focus_window();
        const im = Main.inputMethod;
        const {app_id, wm_class} = this._appIdentity(w);
        const hasTextInput = Boolean(im?.currentFocus);
        const sensitive = this._isSensitive(im);
        const caret = hasTextInput ? this._caret : null;

        // Fresh generation bound to this BeginDictation call.
        this._generation++;
        const generation = this._generation;

        if (!sensitive) {
            this._active = {
                generation,
                sender,
                focus: im?.currentFocus ?? null,
                window: w ?? null,
            };
            this._watchSender(sender);
        } else {
            this._clearActive();
        }

        const payload = JSON.stringify({
            generation,
            app_id,
            wm_class,
            has_text_input: hasTextInput,
            sensitive,
            caret,
        });
        invocation.return_value(new GLib.Variant('(s)', [payload]));
    }

    CommitTextAsync([generation, text], invocation) {
        const sender = invocation.get_sender();
        const im = Main.inputMethod;
        const w = global.display.get_focus_window();
        const gen = Number(generation);

        const validText = typeof text === 'string' && text.length > 0 && text.length <= MAX_COMMIT_BYTES;
        const active = this._active;
        const sameSender = Boolean(active && sender && active.sender === sender);
        const sameGen = Boolean(active && gen === active.generation && gen === this._generation);
        const sameFocus = Boolean(active && im?.currentFocus && im.currentFocus === active.focus);
        const sameWindow = Boolean(active && w === active.window);

        if (!validText || !sameSender || !sameGen || !sameFocus || !sameWindow ||
            this._isLockedOrOverview() || this._isSensitive(im)) {
            if (sameSender && !sameGen)
                this._clearActive();
            invocation.return_value(new GLib.Variant('(b)', [false]));
            return;
        }

        let committed = false;
        try {
            im.commit(text);
            committed = true;
        } catch {
            committed = false;
        }
        // One-shot commit per BeginDictation generation.
        this._clearActive();
        invocation.return_value(new GLib.Variant('(b)', [committed]));
    }

    CancelDictationAsync([generation], invocation) {
        const sender = invocation.get_sender();
        const gen = Number(generation);
        if (this._active && this._active.sender === sender && this._active.generation === gen) {
            this._bumpGeneration();
        }
        invocation.return_value(null);
    }
}
