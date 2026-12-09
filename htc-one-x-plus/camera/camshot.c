/* camshot: take one JPEG with the Tegra 3 camera HAL (HAL1), without the Android framework.
 * Camera check 3 for the HTC One X+. Runs like camprobe (Carbon's system at /system,
 * servicemanager running, LD_PRELOAD=libsensorshim.so).
 *
 * Usage: camshot OUT.jpg [none|gralloc] [CAMERA_ID] [HAL_PATH] [VIEWFINDER.ppm]
 *   none:    set_preview_window(NULL); some HALs preview without a window.
 *   gralloc: our own preview_stream_ops backed by buffers from the Tegra gralloc module.
 * With VIEWFINDER.ppm, publish NV21 preview callbacks and wait on stdin for the shutter ('s').
 * Closing stdin cancels the session.
 * Sequence (as CameraService does): set_callbacks, enable messages, set_parameters
 * (largest picture size), set_preview_window, start_preview, wait for AE, take_picture,
 * wait for CAMERA_MSG_COMPRESSED_IMAGE, write the JPEG.
 */
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

/* ---- libhardware (32-bit layouts, Android 5.1) ---------------------------------------- */
struct hw_module_t;
struct hw_device_t;
typedef struct hw_module_methods_t {
    int (*open)(const struct hw_module_t *, const char *, struct hw_device_t **);
} hw_module_methods_t;
typedef struct hw_module_t {
    uint32_t tag; uint16_t module_api_version, hal_api_version;
    const char *id, *name, *author; hw_module_methods_t *methods; void *dso;
    uint32_t reserved[32 - 7];
} hw_module_t;
typedef struct hw_device_t {
    uint32_t tag, version; struct hw_module_t *module; uint32_t reserved[12];
    int (*close)(struct hw_device_t *);
} hw_device_t;
typedef const void *buffer_handle_t;          /* const native_handle_t* */

/* gralloc: hardware/gralloc.h */
typedef struct alloc_device_t {
    hw_device_t common;
    int (*alloc)(struct alloc_device_t *, int w, int h, int format, int usage,
                 buffer_handle_t *handle, int *stride);
    int (*free)(struct alloc_device_t *, buffer_handle_t handle);
    void (*dump)(struct alloc_device_t *, char *buff, int buff_len);
    void *reserved_proc[7];
} alloc_device_t;

/* camera: hardware/camera_common.h, hardware/camera.h, system/camera.h */
typedef struct camera_memory {
    void *data; size_t size; void *handle;
    void (*release)(struct camera_memory *mem);
} camera_memory_t;
struct camera_info { int facing, orientation; uint32_t device_version;
                     const void *chars; int resource_cost; char **conf; size_t nconf;
                     uint32_t pad[16]; };
typedef struct camera_module {
    hw_module_t common;
    int (*get_number_of_cameras)(void);
    int (*get_camera_info)(int, struct camera_info *);
    void *more[12];
} camera_module_t;
typedef struct preview_stream_ops {
    int (*dequeue_buffer)(struct preview_stream_ops *, buffer_handle_t **buffer, int *stride);
    int (*enqueue_buffer)(struct preview_stream_ops *, buffer_handle_t *buffer);
    int (*cancel_buffer)(struct preview_stream_ops *, buffer_handle_t *buffer);
    int (*set_buffer_count)(struct preview_stream_ops *, int count);
    int (*set_buffers_geometry)(struct preview_stream_ops *, int w, int h, int format);
    int (*set_crop)(struct preview_stream_ops *, int left, int top, int right, int bottom);
    int (*set_usage)(struct preview_stream_ops *, int usage);
    int (*set_swap_interval)(struct preview_stream_ops *, int interval);
    int (*get_min_undequeued_buffer_count)(const struct preview_stream_ops *, int *count);
    int (*lock_buffer)(struct preview_stream_ops *, buffer_handle_t *buffer);
    int (*set_timestamp)(struct preview_stream_ops *, int64_t timestamp);
} preview_stream_ops_t;
typedef void (*notify_cb_t)(int32_t msg, int32_t ext1, int32_t ext2, void *user);
typedef void (*data_cb_t)(int32_t msg, const camera_memory_t *data, unsigned int index,
                          void *metadata, void *user);
typedef void (*data_ts_cb_t)(int64_t ts, int32_t msg, const camera_memory_t *data,
                             unsigned int index, void *user);
typedef camera_memory_t *(*get_memory_t)(int fd, size_t buf_size, unsigned int num_bufs, void *user);
struct camera_device;
typedef struct camera_device_ops {
    int (*set_preview_window)(struct camera_device *, preview_stream_ops_t *window);
    void (*set_callbacks)(struct camera_device *, notify_cb_t, data_cb_t, data_ts_cb_t,
                          get_memory_t, void *user);
    void (*enable_msg_type)(struct camera_device *, int32_t);
    void (*disable_msg_type)(struct camera_device *, int32_t);
    int (*msg_type_enabled)(struct camera_device *, int32_t);
    int (*start_preview)(struct camera_device *);
    void (*stop_preview)(struct camera_device *);
    int (*preview_enabled)(struct camera_device *);
    int (*store_meta_data_in_buffers)(struct camera_device *, int);
    int (*start_recording)(struct camera_device *);
    void (*stop_recording)(struct camera_device *);
    int (*recording_enabled)(struct camera_device *);
    void (*release_recording_frame)(struct camera_device *, const void *);
    int (*auto_focus)(struct camera_device *);
    int (*cancel_auto_focus)(struct camera_device *);
    int (*take_picture)(struct camera_device *);
    int (*cancel_picture)(struct camera_device *);
    int (*set_parameters)(struct camera_device *, const char *);
    char *(*get_parameters)(struct camera_device *);
    void (*put_parameters)(struct camera_device *, char *);
    int (*send_command)(struct camera_device *, int32_t, int32_t, int32_t);
    void (*release)(struct camera_device *);
    int (*dump)(struct camera_device *, int);
} camera_device_ops_t;
typedef struct camera_device { hw_device_t common; camera_device_ops_t *ops; void *priv; } camera_device_t;

enum { MSG_ERROR = 0x1, MSG_SHUTTER = 0x2, MSG_FOCUS = 0x4, MSG_PREVIEW_FRAME = 0x10,
       MSG_POSTVIEW_FRAME = 0x40, MSG_RAW_IMAGE = 0x80, MSG_COMPRESSED_IMAGE = 0x100,
       MSG_RAW_IMAGE_NOTIFY = 0x200 };

/* ---- logging ---------------------------------------------------------------------------- */
static double t0;
static double now(void) {
    struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec + ts.tv_nsec / 1e9;
}
#define say(...) do { printf("[%7.3f] ", now() - t0); printf(__VA_ARGS__); printf("\n"); fflush(stdout); } while (0)

/* ---- camera_memory_t from get_memory ------------------------------------------------------ */
struct mem { camera_memory_t m; size_t buffer_size; int mapped; };
static void mem_release(camera_memory_t *m) {
    struct mem *x = (struct mem *)m;
    if (x->mapped) munmap(m->data, m->size); else free(m->data);
    free(x);
}
static camera_memory_t *get_memory(int fd, size_t buf_size, unsigned int num_bufs, void *user) {
    (void)user;
    struct mem *x = calloc(1, sizeof *x);
    if (!x || (num_bufs && buf_size > SIZE_MAX / num_bufs)) { free(x); return NULL; }
    size_t size = buf_size * num_bufs;
    if (fd >= 0) {
        x->m.data = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        if (x->m.data == MAP_FAILED) { say("get_memory: mmap fd %d failed: %s", fd, strerror(errno)); free(x); return NULL; }
        x->mapped = 1;
    } else {
        x->m.data = calloc(1, size ? size : 1);
        if (!x->m.data) { free(x); return NULL; }
    }
    x->buffer_size = buf_size;
    x->m.size = size;
    x->m.release = mem_release;
    return &x->m;
}

/* ---- callbacks --------------------------------------------------------------------------- */
static const char *out_path;
static atomic_int got_jpeg, got_error, focus_done, enqueued;
static void publish_frame(const camera_memory_t *mem, unsigned int index);
static void notify_cb(int32_t msg, int32_t e1, int32_t e2, void *user) {
    (void)user;
    say("notify msg=0x%x ext1=%d ext2=%d", msg, e1, e2);
    if (msg == MSG_ERROR) got_error = 1;
    if (msg == MSG_FOCUS) focus_done = 1;
}
static void data_cb(int32_t msg, const camera_memory_t *data, unsigned int index, void *meta, void *user) {
    (void)meta; (void)user;
    if (msg == MSG_PREVIEW_FRAME) {
        publish_frame(data, index);
        return;
    }
    say("data msg=0x%x index=%u size=%zu", msg, index, data ? data->size : 0);
    if (msg == MSG_COMPRESSED_IMAGE && data && data->data) {
        const uint8_t *p = data->data;
        size_t n = data->size;
        /* the buffer may be larger than the JPEG: cut after the last EOI marker */
        while (n >= 2 && !(p[n - 2] == 0xff && p[n - 1] == 0xd9)) n--;
        if (n < 4 || p[0] != 0xff || p[1] != 0xd8) {
            say("invalid JPEG buffer");
            got_error = 1;
            return;
        }
        FILE *f = fopen(out_path, "wb");
        if (!f) {
            say("open %s: %s", out_path, strerror(errno));
            got_error = 1;
            return;
        }
        size_t written = fwrite(p, 1, n, f);
        int closed = fclose(f);
        if (written != n || closed) {
            say("could not write complete JPEG to %s", out_path);
            got_error = 1;
            return;
        }
        say("wrote %s: %zu bytes", out_path, n);
        got_jpeg = 1;
    }
}
static void data_ts_cb(int64_t ts, int32_t msg, const camera_memory_t *data, unsigned int index, void *user) {
    (void)ts; (void)msg; (void)data; (void)index; (void)user;
}

/* ---- preview window backed by gralloc ----------------------------------------------------- */
#define MAXBUF 16
#define YV12 0x32315659
#define SW_READ_OFTEN 0x3
#define VIEW_WIDTH 240
static alloc_device_t *gralloc_dev;
static int pw_w = 1280, pw_h = 720, pw_fmt = YV12, pw_usage = 0x933, pw_count = 4;
static buffer_handle_t bufs[MAXBUF];
static int buf_stride[MAXBUF], buf_busy[MAXBUF], nbufs;
static atomic_int publish_preview;
static const char *preview_path;
static char *preview_tmp;
static int preview_w, preview_h;

static uint8_t rgb_channel(int v) {
    return v < 0 ? 0 : v > 255 ? 255 : v;
}

static void publish_frame(const camera_memory_t *mem, unsigned int index) {
    if (!publish_preview || !mem || !mem->data) return;
    static double next_frame;
    double t = now();
    if (t < next_frame) return;
    next_frame = t + 0.025;
    size_t slot = ((const struct mem *)mem)->buffer_size;
    size_t y_size = (size_t)preview_w * preview_h;
    if (slot < y_size + y_size / 2 || index >= mem->size / slot) return;
    const uint8_t *y_plane = (const uint8_t *)mem->data + index * slot;
    const uint8_t *chroma = y_plane + y_size; // NV21 interleaves V then U.
    int height = VIEW_WIDTH * preview_h / preview_w;
    if (height <= 0 || height > VIEW_WIDTH) return;

    static uint8_t rgb[VIEW_WIDTH * VIEW_WIDTH * 3];
    uint8_t *dst = rgb;
    for (int y = 0; y < height; y++) {
        int sy = y * preview_h / height;
        for (int x = 0; x < VIEW_WIDTH; x++) {
            int sx = x * preview_w / VIEW_WIDTH;
            int luma = (y_plane[sy * preview_w + sx] - 16) * 298;
            int c = (sy / 2) * preview_w + (sx & ~1);
            int v = chroma[c] - 128, u = chroma[c + 1] - 128;
            *dst++ = rgb_channel((luma + 409 * v + 128) >> 8);
            *dst++ = rgb_channel((luma - 100 * u - 208 * v + 128) >> 8);
            *dst++ = rgb_channel((luma + 516 * u + 128) >> 8);
        }
    }
    FILE *f = fopen(preview_tmp, "wb");
    if (!f) return;
    fprintf(f, "P6\n%d %d\n255\n", VIEW_WIDTH, height);
    size_t written = fwrite(rgb, VIEW_WIDTH * 3, height, f);
    if (!fclose(f) && written == (size_t)height) rename(preview_tmp, preview_path);
}

static int alloc_buffers(void) {
    for (int i = 0; i < nbufs; i++) if (bufs[i]) gralloc_dev->free(gralloc_dev, bufs[i]);
    nbufs = 0;
    for (int i = 0; i < pw_count && i < MAXBUF; i++) {
        int rc = gralloc_dev->alloc(gralloc_dev, pw_w, pw_h, pw_fmt, pw_usage, &bufs[i], &buf_stride[i]);
        if (rc) { say("gralloc alloc %dx%d fmt 0x%x usage 0x%x failed: %d", pw_w, pw_h, pw_fmt, pw_usage, rc); return rc; }
        buf_busy[i] = 0; nbufs++;
    }
    say("gralloc: %d buffers %dx%d fmt 0x%x usage 0x%x stride %d", nbufs, pw_w, pw_h, pw_fmt, pw_usage, buf_stride[0]);
    return 0;
}
static int pw_dequeue(preview_stream_ops_t *w, buffer_handle_t **buffer, int *stride) {
    (void)w;
    if (!nbufs && alloc_buffers()) return -12;
    for (int i = 0; i < nbufs; i++) if (!buf_busy[i]) {
        buf_busy[i] = 1; *buffer = &bufs[i]; *stride = buf_stride[i]; return 0;
    }
    return -11; /* EAGAIN */
}
static int find(buffer_handle_t *b) { for (int i = 0; i < nbufs; i++) if (&bufs[i] == b) return i; return -1; }
static int pw_enqueue(preview_stream_ops_t *w, buffer_handle_t *b) {
    (void)w;
    int i = find(b);
    if (i >= 0) buf_busy[i] = 0;
    enqueued++;
    return 0;
}
static int pw_cancel(preview_stream_ops_t *w, buffer_handle_t *b) {
    (void)w; int i = find(b); if (i >= 0) buf_busy[i] = 0; return 0;
}
static int pw_set_count(preview_stream_ops_t *w, int count) {
    (void)w; say("window: set_buffer_count %d", count); pw_count = count; return nbufs ? alloc_buffers() : 0;
}
static int pw_set_geometry(preview_stream_ops_t *w, int width, int height, int format) {
    (void)w; say("window: set_buffers_geometry %dx%d fmt 0x%x", width, height, format);
    pw_w = width; pw_h = height; if (format) pw_fmt = format; return nbufs ? alloc_buffers() : 0;
}
static int pw_set_crop(preview_stream_ops_t *w, int l, int t, int r, int b) { (void)w; (void)l; (void)t; (void)r; (void)b; return 0; }
static int pw_set_usage(preview_stream_ops_t *w, int usage) {
    (void)w; say("window: set_usage 0x%x", usage); pw_usage = usage | SW_READ_OFTEN; return 0;
}
static int pw_set_swap(preview_stream_ops_t *w, int i) { (void)w; (void)i; return 0; }
static int pw_min_undequeued(const preview_stream_ops_t *w, int *count) { (void)w; *count = 1; return 0; }
static int pw_lock(preview_stream_ops_t *w, buffer_handle_t *b) { (void)w; (void)b; return 0; }
static int pw_set_ts(preview_stream_ops_t *w, int64_t ts) { (void)w; (void)ts; return 0; }
static preview_stream_ops_t window = {
    pw_dequeue, pw_enqueue, pw_cancel, pw_set_count, pw_set_geometry, pw_set_crop,
    pw_set_usage, pw_set_swap, pw_min_undequeued, pw_lock, pw_set_ts,
};

static int open_gralloc(void) {
    void *dso = dlopen("/system/lib/hw/gralloc.tegra.so", RTLD_NOW);
    if (!dso) { say("gralloc dlopen: %s", dlerror()); return -1; }
    hw_module_t *m = dlsym(dso, "HMI");
    hw_device_t *d = NULL;
    int rc = m->methods->open(m, "gpu0", &d);
    say("gralloc module %s: open gpu0 rc=%d", m->name, rc);
    gralloc_dev = (alloc_device_t *)d;
    return rc;
}

/* ---- parameters ------------------------------------------------------------------------- */
static char *param_get(const char *params, const char *key) {
    size_t kl = strlen(key);
    for (const char *p = params; p && *p; ) {
        const char *e = strchr(p, ';');
        size_t len = e ? (size_t)(e - p) : strlen(p);
        if (len > kl && !strncmp(p, key, kl) && p[kl] == '=') return strndup(p + kl + 1, len - kl - 1);
        p = e ? e + 1 : NULL;
    }
    return NULL;
}
static char *param_set(const char *params, const char *key, const char *value) {
    size_t kl = strlen(key), cap = strlen(params) + kl + strlen(value) + 4;
    char *out = malloc(cap); out[0] = 0; int found = 0;
    for (const char *p = params; p && *p; ) {
        const char *e = strchr(p, ';');
        size_t len = e ? (size_t)(e - p) : strlen(p);
        if (*out) strcat(out, ";");
        if (len > kl && !strncmp(p, key, kl) && p[kl] == '=') {
            strcat(out, key); strcat(out, "="); strcat(out, value); found = 1;
        } else strncat(out, p, len);
        p = e ? e + 1 : NULL;
    }
    if (!found) { if (*out) strcat(out, ";"); strcat(out, key); strcat(out, "="); strcat(out, value); }
    return out;
}
static char *largest_size(const char *list) {
    long best = 0; char *bestv = NULL;
    char *dup = strdup(list), *save = NULL;
    for (char *s = strtok_r(dup, ",", &save); s; s = strtok_r(NULL, ",", &save)) {
        int w, h; if (sscanf(s, "%dx%d", &w, &h) == 2 && (long)w * h > best) { best = (long)w * h; free(bestv); bestv = strdup(s); }
    }
    free(dup);
    return bestv;
}

static int wait_for(atomic_int *flag, double seconds) {
    double end = now() + seconds;
    while (!*flag && !got_error && now() < end) usleep(20000);
    return *flag;
}

static int wait_for_shutter(void) {
    struct pollfd input = { .fd = STDIN_FILENO, .events = POLLIN };
    while (!got_error) {
        int rc = poll(&input, 1, 200);
        if (rc < 0 && errno == EINTR) continue;
        if (rc < 0) break;
        if (rc > 0) {
            char byte;
            return read(STDIN_FILENO, &byte, 1) == 1 && byte == 's';
        }
    }
    return 0;
}

static const char *viewfinder_size(char *sizes) {
    if (!sizes) return NULL;
    const char *best = NULL;
    int best_distance = INT32_MAX;
    char *rest = NULL;
    for (char *size = strtok_r(sizes, ",", &rest); size; size = strtok_r(NULL, ",", &rest)) {
        int w, h;
        if (sscanf(size, "%dx%d", &w, &h) == 2 && w * 3 == h * 4 && w <= 1280 &&
                abs(w - 640) < best_distance) {
            best = size;
            best_distance = abs(w - 640);
        }
    }
    return best;
}

int main(int argc, char **argv) {
    out_path = argc > 1 ? argv[1] : "/cache/witness/shot.jpg";
    const char *mode = argc > 2 ? argv[2] : "none";
    const char *id = argc > 3 ? argv[3] : "0";
    const char *hal = argc > 4 ? argv[4] : "/system/lib/hw/camera.tegra.so";
    preview_path = argc > 5 ? argv[5] : NULL;
    if (preview_path && asprintf(&preview_tmp, "%s.tmp", preview_path) < 0) return 2;
    t0 = now();
    say("camshot out=%s mode=%s camera=%s hal=%s", out_path, mode, id, hal);

    void *dso = dlopen(hal, RTLD_NOW);
    if (!dso) { say("dlopen: %s", dlerror()); return 2; }
    camera_module_t *m = dlsym(dso, "HMI");
    int n = m->get_number_of_cameras();
    say("cameras: %d", n);
    for (int i = 0; i < n; i++) {
        struct camera_info info; memset(&info, 0, sizeof info);
        int rc = m->get_camera_info(i, &info);
        say("camera %d: rc=%d facing=%d orientation=%d", i, rc, info.facing, info.orientation);
    }

    int use_window = !strcmp(mode, "gralloc");
    if (use_window && open_gralloc()) return 3;

    hw_device_t *dev = NULL;
    int rc = m->common.methods->open(&m->common, id, &dev);
    say("open rc=%d", rc);
    if (rc || !dev) return 4;
    camera_device_t *cam = (camera_device_t *)dev;

    cam->ops->set_callbacks(cam, notify_cb, data_cb, data_ts_cb, get_memory, NULL);
    cam->ops->enable_msg_type(cam, MSG_ERROR | MSG_SHUTTER | MSG_FOCUS | MSG_COMPRESSED_IMAGE);

    char *p = cam->ops->get_parameters(cam);
    char *sizes = param_get(p, "picture-size-values");
    char *focus = param_get(p, "focus-mode");
    int autofocus = focus && !strcmp(focus, "auto");
    free(focus);
    char *big = sizes ? largest_size(sizes) : NULL;
    say("picture-size-values=%s", sizes ? sizes : "(none)");
    char *q = param_set(p, "picture-size", big ? big : "3264x2448");
    char *q2 = param_set(q, "jpeg-quality", "95");
    if (preview_path) {
        char *preview_sizes = param_get(p, "preview-size-values");
        const char *preview_size = viewfinder_size(preview_sizes);
        if (preview_size) {
            say("viewfinder preview-size=%s", preview_size);
            char *with_size = param_set(q2, "preview-size", preview_size);
            free(q2);
            q2 = with_size;
        }
        free(preview_sizes);
        char *nv21 = param_set(q2, "preview-format", "yuv420sp");
        free(q2);
        q2 = nv21;
    }
    if (cam->ops->put_parameters) cam->ops->put_parameters(cam, p); else free(p);
    rc = cam->ops->set_parameters(cam, q2);
    say("set_parameters picture-size=%s rc=%d", big ? big : "3264x2448", rc);
    free(q); free(q2); free(sizes); free(big);
    if (preview_path) {
        p = cam->ops->get_parameters(cam);
        char *size = param_get(p, "preview-size");
        char *format = param_get(p, "preview-format");
        int valid = size && sscanf(size, "%dx%d", &preview_w, &preview_h) == 2 &&
            preview_w > 0 && preview_h > 0 && !(preview_w % 2) && !(preview_h % 2) &&
            format && !strcmp(format, "yuv420sp");
        say("preview callback: %s %s", size ? size : "(no size)", format ? format : "(no format)");
        if (cam->ops->put_parameters) cam->ops->put_parameters(cam, p); else free(p);
        free(size);
        free(format);
        if (!valid) {
            cam->ops->release(cam);
            dev->close(dev);
            return 5;
        }
        cam->ops->enable_msg_type(cam, MSG_PREVIEW_FRAME);
    }

    rc = cam->ops->set_preview_window(cam, use_window ? &window : NULL);
    say("set_preview_window(%s) rc=%d", use_window ? "gralloc" : "NULL", rc);
    publish_preview = preview_path != NULL;
    rc = cam->ops->start_preview(cam);
    say("start_preview rc=%d enabled=%d", rc, cam->ops->preview_enabled(cam));
    int cancelled = 0;
    if (rc == 0) {
        if (preview_path) cancelled = !wait_for_shutter() && !got_error;
        else usleep(3000000);
        publish_preview = 0;
        if (preview_path) cam->ops->disable_msg_type(cam, MSG_PREVIEW_FRAME);
        say("before capture: %d buffers enqueued", enqueued);
        if (!cancelled && !got_error) {
            if (autofocus && cam->ops->auto_focus && !cam->ops->auto_focus(cam)) {
                if (!wait_for(&focus_done, 2) && cam->ops->cancel_auto_focus)
                    cam->ops->cancel_auto_focus(cam);
            }
            rc = cam->ops->take_picture(cam);
            say("take_picture rc=%d", rc);
            if (rc == 0) {
                if (wait_for(&got_jpeg, 20)) say("JPEG received");
                else say("no JPEG (error=%d)", got_error);
            }
        }
        cam->ops->stop_preview(cam);
    }
    cam->ops->release(cam);
    say("close rc=%d", dev->close(dev));
    say("done: %s", got_jpeg ? "OK" : "FAILED");
    return got_jpeg ? 0 : cancelled ? 3 : 1;
}
