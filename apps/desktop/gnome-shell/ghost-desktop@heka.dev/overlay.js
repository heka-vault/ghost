// Only digits, logical rectangles and emphasis cross this boundary. Keep
// actors out of Shell's chrome/input region and never request keyboard focus.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

function inside([x, y, w, h], [left, top, width, height]) {
    return w > 0 && h > 0 && x >= left && y >= top &&
        x + w <= left + width && y + h <= top + height;
}

function overlaps([x, y, w, h], [a, b, c, d]) {
    return x < a + c && a < x + w && y < b + d && b < y + h;
}

function parse(json, frame) {
    if (json.length > 2048)
        return null;
    const data = JSON.parse(json);
    if (!Number.isInteger(data?.size) || data.size < 16 || data.size > 40 ||
        !Array.isArray(data.marks) || !data.marks.length || data.marks.length > 6)
        return null;
    const seen = new Set();
    for (const mark of data.marks) {
        if (typeof mark?.number !== 'string' || !/^[1-9][0-9]{0,19}$/.test(mark.number) ||
            seen.has(mark.number) || typeof mark.highlight !== 'boolean' ||
            typeof mark.pin !== 'boolean' || !Array.isArray(mark.rect) ||
            mark.rect.length !== 4 || !mark.rect.every(Number.isSafeInteger) ||
            !inside(mark.rect, frame))
            return null;
        seen.add(mark.number);
    }
    return data;
}

// Try corners, then adjacent edges. Never drift away from a control looking
// for space. The worker keeps even an unplaceable number in its spoken list.
function place([x, y, w, h], width, height, frame, used) {
    for (const left of [x, x + w - width]) {
        for (const top of [y, y + h - height, y - height, y + h]) {
            const box = [left, top, width, height];
            if (inside(box, frame) && !used.some(other => overlaps(box, other)))
                return box;
        }
    }
    return null;
}

export class Overlay {
    _actors = [];
    _signals = [];

    clear() {
        this._owner = null;
        if (this._watch)
            Gio.bus_unwatch_name(this._watch);
        this._watch = 0;
        if (this._expiry)
            GLib.Source.remove(this._expiry);
        this._expiry = 0;
        for (const [object, id] of this._signals)
            object.disconnect(id);
        this._signals = [];
        for (const actor of this._actors)
            actor.destroy();
        this._actors = [];
    }

    _renew() {
        if (this._expiry)
            GLib.Source.remove(this._expiry);
        this._expiry = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1500, () => {
            this._expiry = 0;
            this.clear();
            return GLib.SOURCE_REMOVE;
        });
    }

    keep(owner, revision, anchor) {
        if (this._owner !== owner || this._revision !== revision)
            return false;
        if (anchor?.revision !== revision) {
            this.clear();
            return false;
        }
        this._renew();
        return true;
    }

    _watchChanges(owner) {
        this._watch = Gio.bus_watch_name_on_connection(Gio.DBus.session, owner,
            Gio.BusNameWatcherFlags.NONE, null, () => {
                if (this._owner === owner)
                    this.clear();
            });
        const listen = (object, name, fn = () => this.clear()) =>
            this._signals.push([object, object.connect(name, fn)]);
        for (const signal of ['position-changed', 'size-changed', 'unmanaged', 'notify::minimized'])
            listen(global.display.get_focus_window(), signal);
        listen(Main.overview, 'showing');
        listen(Main.sessionMode, 'updated');
        listen(global.stage, 'captured-event', (_stage, event) => {
            if (event.type() === Clutter.EventType.SCROLL)
                this.clear();
            return Clutter.EVENT_PROPAGATE;
        });
        this._renew();
    }

    _add(actor) {
        // Shell can destroy uiGroup children before the bus watch fires
        // during shutdown. Never call destroy() on a disposed actor.
        actor.connect('destroy', () => {
            this._actors = this._actors.filter(a => a !== actor);
        });
        this._actors.push(actor);
        Main.uiGroup.add_child(actor);
    }

    _draw(mark, size, frame, used) {
        const accent = mark.pin ? '#ffeb3b' : mark.highlight ? '#66ffff' : '#ffffff';
        const label = new St.Label({
            reactive: false, can_focus: false, text: mark.number,
            style: `font-size: ${size}px; font-weight: bold; color: #000000; ` +
                `background-color: ${accent}; border: 2px solid #000000; ` +
                'border-radius: 6px; padding: 0 5px;',
        });
        this._add(label);
        label.clutter_text.reactive = false;
        const [, , w, h] = label.get_preferred_size();
        const box = place(mark.rect, Math.ceil(w), Math.ceil(h), frame, used);
        if (!box) {
            this._actors.pop().destroy();
            return false;
        }
        used.push(box);
        label.set_position(box[0], box[1]);
        label.set_size(box[2], box[3]);
        if (mark.highlight || mark.pin) {
            const [x, y, width, height] = mark.rect;
            const outline = new St.Widget({
                reactive: false, can_focus: false, x, y, width, height,
                style: `border: 3px solid ${accent}; box-shadow: 0 0 0 2px #000000;`,
            });
            this._add(outline);
            Main.uiGroup.set_child_below_sibling(outline, this._actors[0]);
        }
        return true;
    }

    show(owner, anchor, json) {
        this.clear();
        try {
            const data = parse(json, anchor.frame);
            if (!data)
                return 0;
            const used = [];
            let mask = 0;
            for (const [i, mark] of data.marks.entries()) {
                const monitor = Main.layoutManager.monitors.find(m =>
                    inside(mark.rect, [m.x, m.y, m.width, m.height]));
                if (!monitor)
                    continue;
                const [x, y, w, h] = anchor.frame;
                const left = Math.max(x, monitor.x);
                const top = Math.max(y, monitor.y);
                const frame = [left, top, Math.min(x + w, monitor.x + monitor.width) - left,
                    Math.min(y + h, monitor.y + monitor.height) - top];
                if (this._draw(mark, data.size, frame, used))
                    mask |= 1 << i;
            }
            if (mask) {
                this._owner = owner;
                this._revision = anchor.revision;
                this._watchChanges(owner);
            }
            return mask;
        } catch {
            // Bad input or an unavailable Shell feature must leave no actors.
            this.clear();
            return 0;
        }
    }
}
