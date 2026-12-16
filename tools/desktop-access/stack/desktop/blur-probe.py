"""Generate an instrumentation-only SceneFX source from the patched lab source on stdin."""

import sys

source = sys.stdin.read()
assert sys.argv[1] in ("old", "fixed") and sys.argv[2] in ("black", "red")
if sys.argv[1] == "old":
    source = source.replace("calculate_visibility && !fx_pass->has_blur", "calculate_visibility")
marker = (
    "struct fx_gles_render_pass *fx_pass = fx_get_render_pass(render_pass);"
    "\n\tbool should_compensate_blur = false;"
)
assert source.count(marker) == 1
# Simulate two possible previous contents beneath the opaque Foot window in
# edges.py. The render list, client buffers and visibility remain unchanged.
print(
    source.replace(
        marker,
        marker
        + """
    pixman_region32_union_rect(&render_data.damage, &render_data.damage,
        0, 0, buffer->width, buffer->height);
    wlr_render_pass_add_rect(render_pass, &(struct wlr_render_rect_options){
        .box = {752, 320, 90, 240},
        .color = {.a = 1, .r = RED},
    });
""".replace("RED", "1" if sys.argv[2] == "red" else "0"),
    )
)
