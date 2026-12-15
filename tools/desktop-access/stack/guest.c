// Run only inside vm.sh. No graphics or input devices are passed through.
#include <assert.h>
#include <fcntl.h>
#include <linux/uinput.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <xf86drmMode.h>

static long now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000000000L + ts.tv_nsec;
}

int main(void) {
    assert(access("/guest-only", F_OK) == 0);
    int d = open("/dev/dri/card0", O_RDWR);
    drmModeRes *res = drmModeGetResources(d);
    assert(res && res->count_crtcs);
    drmModeCrtc *crtc = drmModeGetCrtc(d, res->crtcs[0]);
    assert(crtc && crtc->buffer_id);
    drmModeFB2 *fb = drmModeGetFB2(d, crtc->buffer_id);
    assert(fb && fb->handles[0]);
    struct drm_mode_map_dumb map = {.handle = fb->handles[0]};
    assert(!ioctl(d, DRM_IOCTL_MODE_MAP_DUMB, &map));
    volatile unsigned *pixels = mmap(NULL, fb->height * fb->pitches[0],
        PROT_READ, MAP_SHARED, d, map.offset);
    assert(pixels != MAP_FAILED);
    printf("vkms %ux%u\n", fb->width, fb->height);
    int f = open("/dev/fb0", O_RDWR);
    assert(f >= 0);
    int u = open("/dev/uinput", O_WRONLY);
    assert(u >= 0);
    struct uinput_setup setup = {.name="guest-fixture", .id.bustype=BUS_VIRTUAL};
    assert(!ioctl(u, UI_SET_EVBIT, EV_REL));
    assert(!ioctl(u, UI_SET_RELBIT, REL_X));
    assert(!ioctl(u, UI_DEV_SETUP, &setup));
    assert(!ioctl(u, UI_DEV_CREATE));
    int r = -1;
    for (int i = 0; i < 16; ++i) {
        char path[64], name[128];
        snprintf(path, sizeof path, "/dev/input/event%d", i);
        r = open(path, O_RDONLY);
        if (r >= 0 && ioctl(r, EVIOCGNAME(sizeof name), name) > 0 &&
            !strcmp(name, setup.name)) break;
        close(r);
        r = -1;
    }
    assert(r >= 0);
    for (int i = 0; i < 35; i++) {
        unsigned color = i % 2 ? 0xffffff : 0;
        int offset = fb->pitches[0] * 300 + 400 * 4;
        assert(pwrite(f, &color, 4, offset) == 4);
        unsigned pixel = pixels[offset / 4];
        assert((pixel & 0xffffff) == color);
        long start = now();
        struct input_event events[2] = {
            {.type=EV_REL, .code=REL_X, .value=pixel ? 400 : -400},
            {.type=EV_SYN, .code=SYN_REPORT}
        }, got[2];
        assert(write(u, events, sizeof events) == sizeof events);
        assert(read(r, got, sizeof got) == sizeof got);
        assert(got[0].value == events[0].value);
        long delta = now() - start;
        if (i >= 5) printf("ns %ld\n", delta);
    }
    ioctl(u, UI_DEV_DESTROY);
}
