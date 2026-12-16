// Loaded only by the Xvfb fixture.
#include <X11/extensions/shape.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XTest.h>
#include <X11/extensions/Xcomposite.h>
#include <X11/extensions/Xdamage.h>
#include <X11/extensions/Xfixes.h>
#include <X11/extensions/XInput2.h>
#include <stdio.h>
#include <assert.h>

static Display *d;
static Window root;
static Pixmap image;
static Damage damage;
static int event_base;
static int master;

static unsigned long pixel(Drawable source) {
    XImage *frame = XGetImage(d, source, 0, 0, 800, 600, AllPlanes, ZPixmap);
    unsigned long color = XGetPixel(frame, 400, 300);
    XDestroyImage(frame);
    return color & 0xffffff;
}

void setup(Window w) {
    d = XOpenDisplay(NULL);
    assert(d);
    root = DefaultRootWindow(d);
    int major = 2, minor = 0, error;
    assert(XIQueryVersion(d, &major, &minor) == Success);
    int count;
    XIDeviceInfo *devices = XIQueryDevice(d, XIAllMasterDevices, &count);
    for (int i = 0; i < count; i++)
        if (devices[i].use == XIMasterPointer) master = devices[i].deviceid;
    XIFreeDeviceInfo(devices);
    assert(master);
    Atom type;
    int format;
    unsigned long n, remaining;
    unsigned char *list = NULL;
    assert(XGetWindowProperty(d, root, XInternAtom(d, "_NET_CLIENT_LIST_STACKING", False),
        0, 64, False, AnyPropertyType, &type, &format, &n, &remaining, &list) == Success);
    assert(n && format == 32 && ((Window *)list)[n-1] == w);
    XFree(list);
    assert(XDamageQueryExtension(d, &event_base, &error));
    XCompositeRedirectWindow(d, w, CompositeRedirectAutomatic);
    image = XCompositeNameWindowPixmap(d, w);
    damage = XDamageCreate(d, w, XDamageReportNonEmpty);
    XSetWindowAttributes attrs = {.override_redirect = True, .background_pixel = 0xff0000};
    Window label = XCreateWindow(d, root, 390, 290, 20, 20, 0, CopyFromParent,
        InputOutput, CopyFromParent, CWOverrideRedirect | CWBackPixel, &attrs);
    XserverRegion empty = XFixesCreateRegion(d, NULL, 0);
    XFixesSetWindowShapeRegion(d, label, ShapeInput, 0, 0, empty);
    XMapRaised(d, label);
    fprintf(stderr, "root=%lx redirected=%lx\n", pixel(root), pixel(image));
}

int matches(int white) {
    XEvent ev;
    if (!XCheckTypedEvent(d, event_base + XDamageNotify, &ev))
        return 0;
    XDamageSubtract(d, damage, None, None);
    return pixel(image) == (white ? 0xffffff : 0);
}

void move(int x, int y) {
    XTestFakeMotionEvent(d, -1, x, y, 0);
    XFlush(d);
}

int cursor_x(void) {
    XFixesCursorImage *c = XFixesGetCursorImage(d);
    int x = c->x;
    Window r, child;
    double rx, ry, wx, wy;
    XIButtonState buttons = {0};
    XIModifierState mods;
    XIGroupState group;
    assert(XIQueryPointer(d, master, root, &r, &child, &rx, &ry, &wx, &wy,
                          &buttons, &mods, &group));
    assert(rx == x && ry == c->y);
    XFree(buttons.mask);
    XFree(c);
    return x;
}

void button(int down) {
    XTestFakeButtonEvent(d, 1, down, 0);
    XFlush(d);
}

// Read the final output of one Wayland compositor running inside private Xvfb.
// No redirection or overlay here. Clients of the compositor are native Wayland.
void nested_setup(void) {
    d = XOpenDisplay(NULL);
    assert(d);
    root = DefaultRootWindow(d);
}

int nested_matches(int white) {
    return pixel(root) == (white ? 0xffffff : 0);
}
