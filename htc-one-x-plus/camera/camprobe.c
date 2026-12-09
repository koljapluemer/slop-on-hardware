/* camprobe: load the Tegra camera HAL (HAL1) without the Android framework, list the
 * cameras, open one, and print its parameters. Camera check 2 for the HTC One X+.
 *
 * Runs under our own PID 1 with Carbon's system partition mounted at /system. The binary's
 * interpreter is /system/bin/linker (bionic), so it uses Carbon's own libc and libdl.
 * Usage: camprobe [HAL_PATH] [CAMERA_ID]
 * Build: see build.sh (Android NDK, armv7a, API 21, PIE).
 */
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

/* hardware/libhardware/include/hardware/hardware.h (32-bit layout) */
struct hw_module_t;
struct hw_device_t;
typedef struct hw_module_methods_t {
    int (*open)(const struct hw_module_t *module, const char *id, struct hw_device_t **device);
} hw_module_methods_t;
typedef struct hw_module_t {
    uint32_t tag;
    uint16_t module_api_version;
    uint16_t hal_api_version;
    const char *id;
    const char *name;
    const char *author;
    hw_module_methods_t *methods;
    void *dso;
    uint32_t reserved[32 - 7];
} hw_module_t;
typedef struct hw_device_t {
    uint32_t tag;
    uint32_t version;
    struct hw_module_t *module;
    uint32_t reserved[12];
    int (*close)(struct hw_device_t *device);
} hw_device_t;

/* hardware/camera_common.h (Android 5.1) */
struct camera_info {
    int facing;
    int orientation;
    uint32_t device_version;
    const void *static_camera_characteristics;
    int resource_cost;                 /* only filled by module API >= 2.4 */
    char **conflicting_devices;
    size_t conflicting_devices_length;
    uint32_t pad[16];                  /* slack in case the blob writes more */
};
typedef struct camera_module {
    hw_module_t common;
    int (*get_number_of_cameras)(void);
    int (*get_camera_info)(int camera_id, struct camera_info *info);
    int (*set_callbacks)(const void *callbacks);
    void (*get_vendor_tag_ops)(void *ops);
    int (*open_legacy)(const struct hw_module_t *module, const char *id,
                       uint32_t halVersion, struct hw_device_t **device);
    void *reserved[7];
} camera_module_t;

/* hardware/camera.h (HAL1 device ops) */
struct camera_device;
typedef struct camera_device_ops {
    int (*set_preview_window)(struct camera_device *, void *window);
    void (*set_callbacks)(struct camera_device *, void *notify_cb, void *data_cb,
                          void *data_cb_timestamp, void *get_memory, void *user);
    void (*enable_msg_type)(struct camera_device *, int32_t msg_type);
    void (*disable_msg_type)(struct camera_device *, int32_t msg_type);
    int (*msg_type_enabled)(struct camera_device *, int32_t msg_type);
    int (*start_preview)(struct camera_device *);
    void (*stop_preview)(struct camera_device *);
    int (*preview_enabled)(struct camera_device *);
    int (*store_meta_data_in_buffers)(struct camera_device *, int enable);
    int (*start_recording)(struct camera_device *);
    void (*stop_recording)(struct camera_device *);
    int (*recording_enabled)(struct camera_device *);
    void (*release_recording_frame)(struct camera_device *, const void *opaque);
    int (*auto_focus)(struct camera_device *);
    int (*cancel_auto_focus)(struct camera_device *);
    int (*take_picture)(struct camera_device *);
    int (*cancel_picture)(struct camera_device *);
    int (*set_parameters)(struct camera_device *, const char *parms);
    char *(*get_parameters)(struct camera_device *);
    void (*put_parameters)(struct camera_device *, char *);
    int (*send_command)(struct camera_device *, int32_t cmd, int32_t arg1, int32_t arg2);
    void (*release)(struct camera_device *);
    int (*dump)(struct camera_device *, int fd);
} camera_device_ops_t;
typedef struct camera_device {
    hw_device_t common;
    camera_device_ops_t *ops;
    void *priv;
} camera_device_t;

static double t0;
static double now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec + ts.tv_nsec / 1e9;
}
#define say(...) do { printf("[%7.3f] ", now() - t0); printf(__VA_ARGS__); printf("\n"); fflush(stdout); } while (0)

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "/system/lib/hw/camera.tegra.so";
    const char *id = argc > 2 ? argv[2] : "0";
    t0 = now();
    say("dlopen %s", path);
    void *dso = dlopen(path, RTLD_NOW);
    if (!dso) { say("dlopen failed: %s", dlerror()); return 2; }
    camera_module_t *m = dlsym(dso, "HMI");
    if (!m) { say("no HMI symbol: %s", dlerror()); return 3; }
    say("module id=%s name=%s author=%s module_api=0x%x hal_api=0x%x",
        m->common.id, m->common.name, m->common.author,
        m->common.module_api_version, m->common.hal_api_version);

    int n = m->get_number_of_cameras();
    say("cameras: %d", n);
    for (int i = 0; i < n; i++) {
        struct camera_info info;
        memset(&info, 0, sizeof info);
        int rc = m->get_camera_info(i, &info);
        say("camera %d: rc=%d facing=%d orientation=%d device_version=0x%x", i, rc,
            info.facing, info.orientation, info.device_version);
    }

    hw_device_t *dev = NULL;
    say("open camera %s", id);
    int rc = m->common.methods->open(&m->common, id, &dev);
    say("open rc=%d dev=%p", rc, (void *)dev);
    if (rc || !dev) return 4;
    camera_device_t *cam = (camera_device_t *)dev;
    say("device tag=0x%x version=0x%x ops=%p", dev->tag, dev->version, (void *)cam->ops);

    char *p = cam->ops->get_parameters(cam);
    if (p) {
        say("parameters (%zu bytes):", strlen(p));
        for (char *s = strtok(p, ";"); s; s = strtok(NULL, ";")) printf("  %s\n", s);
        fflush(stdout);
        if (cam->ops->put_parameters) cam->ops->put_parameters(cam, p);
    } else {
        say("get_parameters returned NULL");
    }

    say("release");
    cam->ops->release(cam);
    say("close rc=%d", dev->close(dev));
    say("done");
    return 0;
}
