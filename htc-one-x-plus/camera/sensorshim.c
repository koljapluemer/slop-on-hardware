/* sensorshim (camera shim): LD_PRELOAD library for running NVIDIA's Tegra 3 camera HAL without Android.
 *
 * camera.vendor.tegra.so's ASDSensorListener (auto scene detection) uses
 * android::SensorManager from libgui. In Android 5.1 its constructor and createEventQueue()
 * loop until the "sensorservice" binder service exists, which lives inside system_server.
 * Without it the HAL waits forever (with servicemanager) or aborts (without). Replacing
 * three methods turns this into "no sensors": ASDSensorListener::initialize() checks for
 * a null event queue, logs, and gives up. Scene detection is lost; capture is unaffected.
 *
 * The signatures follow the ARM C++ ABI: `this` in r0; a non-trivial return (sp<>) uses
 * a hidden result pointer in r0 and `this` moves to r1.
 */
#include <stdio.h>

static void note(const char *what) { fprintf(stderr, "sensorshim: %s\n", what); }

/* android::SensorManager::SensorManager() (complete and base constructors) */
void _ZN7android13SensorManagerC1Ev(void *self) { (void)self; note("SensorManager() -> no-op"); }
void _ZN7android13SensorManagerC2Ev(void *self) { (void)self; note("SensorManager() base -> no-op"); }

/* android::Sensor const* android::SensorManager::getDefaultSensor(int type) */
const void *_ZN7android13SensorManager16getDefaultSensorEi(void *self, int type) {
    (void)self; (void)type; note("getDefaultSensor -> NULL"); return 0;
}

/* android::sp<android::SensorEventQueue> android::SensorManager::createEventQueue() */
void _ZN7android13SensorManager16createEventQueueEv(void **result, void *self) {
    (void)self; *result = 0; note("createEventQueue -> NULL");
}

/* ---- SurfaceFlinger: HTC's libposteffect.so asks for the display size --------------------
 * via SurfaceComposerClient, which waits forever for the "SurfaceFlinger" service.
 * Both functions are static. */
#include <stdint.h>
struct DisplayInfo {                     /* ui/DisplayInfo.h, Android 5.1 */
    uint32_t w, h;
    float xdpi, ydpi, fps, density;
    uint8_t orientation;
    uint8_t secure;
    int64_t appVsyncOffset, presentationDeadline;
};
/* static sp<IBinder> SurfaceComposerClient::getBuiltInDisplay(int32_t id) */
void _ZN7android21SurfaceComposerClient17getBuiltInDisplayEi(void **result, int id) {
    (void)id; *result = 0; note("getBuiltInDisplay -> NULL");
}
/* static status_t SurfaceComposerClient::getDisplayInfo(const sp<IBinder>&, DisplayInfo*) */
int _ZN7android21SurfaceComposerClient14getDisplayInfoERKNS_2spINS_7IBinderEEEPNS_11DisplayInfoE(
        const void *display, struct DisplayInfo *info) {
    (void)display;
    info->w = 720; info->h = 1280; info->xdpi = info->ydpi = 312.0f;
    info->fps = 60.0f; info->density = 2.0f; info->orientation = 0; info->secure = 1;
    info->appVsyncOffset = 0; info->presentationDeadline = 16666667;
    note("getDisplayInfo -> 720x1280");
    return 0;
}

/* ---- Diagnostics: log binder transactions (set CAMSHIM_BINDER_LOG=1) ------------------
 * Interposes ioctl(). For BINDER_WRITE_READ it walks the write buffer and, for every
 * BC_TRANSACTION, prints the target handle, the code and the UTF-16 strings in the parcel
 * (interface token and, for getService/checkService, the service name). */
#include <dlfcn.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define BINDER_WRITE_READ 0xc0186201u
#define BC_TRANSACTION 0x40286300u
#define BC_REPLY 0x40286301u

struct bwr { long write_size, write_consumed; unsigned long write_buffer;
             long read_size, read_consumed; unsigned long read_buffer; };
struct btd { uint32_t target, cookie, code, flags; int32_t pid; uint32_t euid;
             uint32_t data_size, offsets_size; uintptr_t buffer, offsets; };

static void dump_strings(const uint8_t *p, uint32_t n) {
    for (uint32_t i = 0; i + 8 <= n; i += 4) {
        int32_t len; memcpy(&len, p + i, 4);
        if (len <= 0 || len > 128 || i + 4 + (uint32_t)len * 2 > n) continue;
        char s[130]; int ok = 1;
        for (int k = 0; k < len; k++) {
            uint16_t c; memcpy(&c, p + i + 4 + k * 2, 2);
            if (c < 0x20 || c > 0x7e) { ok = 0; break; }
            s[k] = (char)c;
        }
        if (!ok) continue;
        s[len] = 0;
        fprintf(stderr, " \"%s\"", s);
        i += ((4 + len * 2 + 2 + 3) & ~3u) - 4;
    }
}

int ioctl(int fd, int req, ...) {
    static int (*real)(int, int, ...);
    static int log = -1;
    va_list ap; va_start(ap, req); void *arg = va_arg(ap, void *); va_end(ap);
    if (!real) real = (int (*)(int, int, ...))dlsym(RTLD_NEXT, "ioctl");
    if (log < 0) log = getenv("CAMSHIM_BINDER_LOG") != NULL;
    if (log && (unsigned)req == BINDER_WRITE_READ && arg) {
        struct bwr *b = arg;
        const uint8_t *w = (const uint8_t *)b->write_buffer + b->write_consumed;
        long left = b->write_size - b->write_consumed;
        while (left >= 4) {
            uint32_t cmd; memcpy(&cmd, w, 4); w += 4; left -= 4;
            uint32_t sz = (cmd >> 16) & 0x3fff;
            if ((cmd == BC_TRANSACTION || cmd == BC_REPLY) && left >= (long)sizeof(struct btd)) {
                struct btd t; memcpy(&t, w, sizeof t);
                fprintf(stderr, "binder: %s handle=%u code=%u size=%u",
                        cmd == BC_TRANSACTION ? "transaction" : "reply",
                        t.target, t.code, t.data_size);
                dump_strings((const uint8_t *)t.buffer, t.data_size);
                fprintf(stderr, "\n");
            }
            if ((long)sz > left) break;
            w += sz; left -= sz;
        }
    }
    return real(fd, req, arg);
}
