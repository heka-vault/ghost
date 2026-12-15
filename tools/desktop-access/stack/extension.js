// Installed only in lab.py's private HOME.
import St from "gi://St";
import Clutter from 'gi://Clutter';
import Shell from 'gi://Shell';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import GdkPixbuf from 'gi://GdkPixbuf';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export default class Probe {
    enable() {
        if (!GLib.get_home_dir().startsWith('/tmp/ghost-stack-') ||
            GLib.getenv('WAYLAND_DISPLAY') !== 'stack-test')
            throw Error('headless fixture only');
        const seat = Clutter.get_default_backend().get_default_seat();
        this.pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        let last = -1;
        let busy = false;
        this.timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 12, () => {
            Main.overview.hide();
            if (GLib.file_test(GLib.get_home_dir() + "/paint", GLib.FileTest.EXISTS)) {
                if (!this.mark) {
                    this.mark = new St.Widget({reactive: false, can_focus: false,
                        x: 390, y: 290, width: 20, height: 20, style: "background-color: red;"});
                    Main.uiGroup.add_child(this.mark);
                }
                return GLib.SOURCE_CONTINUE;
            }
            this.mark?.destroy();
            this.mark = null;
            const actor = global.get_window_actors().find(a =>
                a.meta_window.get_title() === 'Ghost fixture');
            if (busy || !actor || !actor.visible)
                return GLib.SOURCE_CONTINUE;
            const {x, y} = actor.meta_window.get_frame_rect();
            const shot = new Shell.Screenshot();
            const stream = Gio.MemoryOutputStream.new_resizable();
            busy = true;
            shot.screenshot_area(x + 399, y + 299, 2, 2, stream, (obj, result) => {
                busy = false;
                obj.screenshot_area_finish(result);
                stream.close(null);
                const input = Gio.MemoryInputStream.new_from_bytes(stream.steal_as_bytes());
                const pixel = GdkPixbuf.Pixbuf.new_from_stream(input, null).get_pixels()[0];
                if ((pixel === 0 || pixel === 255) && pixel !== last && this.pointer) {
                    last = pixel;
                    const time = GLib.get_monotonic_time();
                    this.pointer.notify_absolute_motion(time, x + (pixel ? 600 : 200), y + 300);
                    console.log('EXT match', time, pixel, JSON.stringify(global.get_pointer()));
                }
            });
            return GLib.SOURCE_CONTINUE;
        });
    }
    disable() {
        GLib.Source.remove(this.timer);
        this.mark?.destroy();
        this.pointer = null;
    }
}
