// Mutter fixture only. One mapped RGB stream on a private PipeWire graph.
#include <assert.h>
#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/param/props.h>

static struct pw_main_loop *main_loop;
static struct pw_stream *stream;
static int value = -1, x = -1, y = -1, frames, damage, cursor, headers;

static void state(void *unused, enum pw_stream_state old, enum pw_stream_state next, const char *error) {
    fprintf(stderr, "SPA %d %s\n", next, error ? error : "");
}
static void process(void *unused) {
    struct pw_buffer *b = pw_stream_dequeue_buffer(stream);
    if (!b) return;
    struct spa_buffer *buf = b->buffer;
    const struct spa_meta_cursor *c =
        spa_buffer_find_meta_data(buf, SPA_META_Cursor, sizeof(*c));
    if (c && c->id) {
        x = c->position.x;
        y = c->position.y;
        cursor++;
    }
    const struct spa_data *d = buf->datas;
    if (d->data && d->chunk->size && d->chunk->stride >= 3200) {
        size_t pos = d->chunk->offset + 300 * d->chunk->stride + 400 * 4;
        assert(pos < d->maxsize);
        value = ((unsigned char *)d->data)[pos];
        frames++;
        struct spa_meta_region *region =
            spa_buffer_find_meta_data(buf, SPA_META_VideoDamage, sizeof(*region));
        if (region && spa_meta_region_is_valid(region)) damage++;
        struct spa_meta_header *h =
            spa_buffer_find_meta_data(buf, SPA_META_Header, sizeof(*h));
        if (h && h->pts != SPA_TIME_INVALID) headers++;
    }
    pw_stream_queue_buffer(stream, b);
}

static void format(void *unused, uint32_t id, const struct spa_pod *param) {
    if (!param || id != SPA_PARAM_Format) return;
    uint8_t data[1024];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(data, sizeof data);
    const struct spa_pod *params[4];
    int types[] = {SPA_META_Cursor, SPA_META_VideoDamage, SPA_META_Header};
    int sizes[] = {sizeof(struct spa_meta_cursor) + sizeof(struct spa_meta_bitmap) +
                   384 * 384 * 4, 32 * sizeof(struct spa_meta_region), sizeof(struct spa_meta_header)};
    for (int i = 0; i < 3; ++i)
        params[i] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
            SPA_PARAM_META_type, SPA_POD_Id(types[i]), SPA_PARAM_META_size, SPA_POD_Int(sizes[i]));
    params[3] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
        SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(1 << SPA_DATA_MemFd),
        SPA_PARAM_BUFFERS_size, SPA_POD_Int(800 * 600 * 4),
        SPA_PARAM_BUFFERS_stride, SPA_POD_Int(3200));
    pw_stream_update_params(stream, params, 4);
}

void start(uint32_t node) {
    pw_init(NULL, NULL);
    main_loop = pw_main_loop_new(NULL);
    static const struct pw_stream_events events = {
        PW_VERSION_STREAM_EVENTS, .state_changed = state, .process = process, .param_changed = format
    };
    stream = pw_stream_new_simple(pw_main_loop_get_loop(main_loop), "fixture",
        pw_properties_new(PW_KEY_MEDIA_TYPE,"Video", PW_KEY_MEDIA_CATEGORY,"Capture", NULL),
        &events, NULL);
    uint8_t data[1024];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(data, sizeof data);
    const struct spa_pod *param = spa_pod_builder_add_object(&b,
        SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat,
        SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
        SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
        SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(4, SPA_VIDEO_FORMAT_BGRx,
            SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRA, SPA_VIDEO_FORMAT_RGBx));
    assert(pw_stream_connect(stream, PW_DIRECTION_INPUT, node,
        PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS, &param, 1) >= 0);
}

int poll_frame(int white) {
    pw_loop_iterate(pw_main_loop_get_loop(main_loop), 0);
    return value == 255 * white;
}

int at(int target) {
    pw_loop_iterate(pw_main_loop_get_loop(main_loop), 0);
    return x == target && y == 300;
}

void finish(void) {
    fprintf(stderr,"LAB SPA frames=%d damage=%d cursor=%d pts=%d last=%d,%d\n",
        frames, damage, cursor, headers, x, y);
    pw_stream_destroy(stream);
    pw_main_loop_destroy(main_loop);
}
