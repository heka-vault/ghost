// Disposable Wayfire 0.10 pixman fixture only. See lab.py's hook experiment.
#include <wayfire/per-output-plugin.hpp>
#include <wayfire/render-manager.hpp>
extern "C" {
#include <wlr/types/wlr_seat.h>
#include <wlr/types/wlr_buffer.h>
}
#include <cstdio>
#include <ctime>
#include <unistd.h>

class Probe : public wf::per_output_plugin_instance_t {
    int last = -1;
    wf::post_hook_t post = [this](wf::auxilliary_buffer_t& src, const wf::render_buffer_t& dst) {
        auto [w,h] = dst.get_size();
        dst.blit(src, {0,0,double(w),double(h)}, {0,0,w,h});
        if (w != 800 || h != 600 || access("armed", F_OK)) return;
        auto& core = wf::get_core();
        auto seat = core.get_current_seat();
        if (!seat->pointer_state.focused_surface) return;
        void *data;
        uint32_t fmt;
        size_t stride;
        if (!wlr_buffer_begin_data_ptr_access(src.get_buffer(), WLR_BUFFER_DATA_PTR_ACCESS_READ,
                                              &data, &fmt, &stride)) return;
        int green = static_cast<unsigned char*>(data)[300 * stride + 400 * 4 + 1];
        wlr_buffer_end_data_ptr_access(src.get_buffer());
        if (!access("paint", F_OK) &&
            wlr_buffer_begin_data_ptr_access(dst.get_buffer(), WLR_BUFFER_DATA_PTR_ACCESS_WRITE,
                                             &data, &fmt, &stride)) {
            for (int y=290; y<310; ++y)
                for (int x=390; x<410; ++x)
                    static_cast<uint32_t*>(data)[y*stride/4+x] = 0xffff0000;
            wlr_buffer_end_data_ptr_access(dst.get_buffer());
            fprintf(stderr, "clean %d\n", green);
        }
        if (last == green || (green != 0 && green != 255)) return;
        last = green;
        timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        long ns = t.tv_sec * 1000000000L + t.tv_nsec;
        int x = green ? 600 : 200;
        core.warp_cursor({double(x),300});
        wlr_seat_pointer_notify_motion(seat, ns/1000000, x, 300);
        wlr_seat_pointer_notify_frame(seat);
        fprintf(stderr, "match %ld %d\n", ns, x);
    };
public:
    void init() override { output->render->add_post(&post); }
    void fini() override { output->render->rem_post(&post); }
};
DECLARE_WAYFIRE_PLUGIN(wf::per_output_plugin_t<Probe>)
