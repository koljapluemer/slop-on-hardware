/*
 * Boot-time escape hatch: did anyone press a volume button while iOS was
 * starting?  Exit 0 = yes, stay in iOS; 1 = no, go on to Linux; 2 = the HID
 * event system never came up, so the caller falls back to its slower escape.
 *
 * Usage: bodo-escape [WINDOW_SECONDS [HID_WAIT_SECONDS [-v]]]  (-v: print every event)
 *
 * Holding a button from power-on works too: its key-down is missed, but the
 * release arrives once the client is listening.  IOHIDEventSystemClient is
 * private API (hosted by backboardd on iOS 8), so everything from IOKit is
 * looked up with dlsym: a missing symbol is exit 2, not a dyld abort.
 */
typedef const struct __CFString *CFStringRef;
typedef struct __CFRunLoop *CFRunLoopRef;
typedef void *Client;
typedef void (*EventCallback)(void *target, void *refcon, void *service, void *event);

extern double CFAbsoluteTimeGetCurrent(void);
extern CFStringRef CFStringCreateWithCString(const void *allocator,
                                             const char *text, unsigned encoding);
extern CFRunLoopRef CFRunLoopGetCurrent(void);
extern int CFRunLoopRunInMode(CFStringRef mode, double seconds, unsigned char once);
extern void *dlopen(const char *path, int mode);
extern void *dlsym(void *handle, const char *symbol);
extern int printf(const char *format, ...);
extern int atoi(const char *text);
extern int usleep(unsigned microseconds);

#define IOKIT "/System/Library/Frameworks/IOKit.framework/Versions/A/IOKit"
#define EVENT_KEYBOARD 3
#define FIELD_USAGE_PAGE 0x30000
#define FIELD_USAGE 0x30001
#define FIELD_DOWN 0x30002
#define PAGE_CONSUMER 0x0c
#define USAGE_VOLUME_UP 0xe9
#define USAGE_VOLUME_DOWN 0xea

static unsigned (*get_type)(void *event);
static long (*get_integer)(void *event, unsigned field);
static volatile int pressed;
static int verbose;

static void on_event(void *target, void *refcon, void *service, void *event)
{
    (void)target;
    (void)refcon;
    (void)service;
    if (verbose) {
        printf("event type %u page %#lx usage %#lx down %ld\n", get_type(event),
               get_integer(event, FIELD_USAGE_PAGE), get_integer(event, FIELD_USAGE),
               get_integer(event, FIELD_DOWN));
    }
    if (get_type(event) != EVENT_KEYBOARD ||
        get_integer(event, FIELD_USAGE_PAGE) != PAGE_CONSUMER) {
        return;
    }
    long usage = get_integer(event, FIELD_USAGE);
    if (usage == USAGE_VOLUME_UP || usage == USAGE_VOLUME_DOWN) {
        printf("Bodo: volume %s %s, staying in iOS\n",
               usage == USAGE_VOLUME_UP ? "up" : "down",
               get_integer(event, FIELD_DOWN) ? "pressed" : "released");
        pressed = 1;
    }
}

int main(int argc, char **argv)
{
    const double window = argc > 1 ? atoi(argv[1]) : 6;
    const double hid_wait = argc > 2 ? atoi(argv[2]) : 60;
    verbose = argc > 3 && argv[3][0] == '-' && argv[3][1] == 'v';
    void *iokit = dlopen(IOKIT, 2 /* RTLD_NOW */);
    Client (*create)(const void *) = 0;
    Client (*create_with_type)(const void *, int, const void *) = 0;
    void (*schedule)(Client, CFRunLoopRef, CFStringRef) = 0;
    void (*register_callback)(Client, EventCallback, void *, void *) = 0;

    if (iokit) {
        create = (Client (*)(const void *))dlsym(iokit, "IOHIDEventSystemClientCreate");
        create_with_type = (Client (*)(const void *, int, const void *))
            dlsym(iokit, "IOHIDEventSystemClientCreateWithType");
        schedule = (void (*)(Client, CFRunLoopRef, CFStringRef))
            dlsym(iokit, "IOHIDEventSystemClientScheduleWithRunLoop");
        register_callback = (void (*)(Client, EventCallback, void *, void *))
            dlsym(iokit, "IOHIDEventSystemClientRegisterEventCallback");
        get_type = (unsigned (*)(void *))dlsym(iokit, "IOHIDEventGetType");
        get_integer = (long (*)(void *, unsigned))dlsym(iokit, "IOHIDEventGetIntegerValue");
    }
    if (!(create || create_with_type) || !schedule || !register_callback ||
        !get_type || !get_integer) {
        printf("Bodo: IOHIDEventSystemClient API not found\n");
        return 2;
    }

    /* Run loop modes compare by string value, so this equals kCFRunLoopDefaultMode. */
    CFStringRef mode = CFStringCreateWithCString(0, "kCFRunLoopDefaultMode", 0x08000100);
    const double start = CFAbsoluteTimeGetCurrent();
    Client client = 0;
    while (!client) {
        if (CFAbsoluteTimeGetCurrent() - start > hid_wait) {
            printf("Bodo: no HID event system after %.0f s\n", hid_wait);
            return 2;
        }
        /* type 1 = monitor: sees events without taking them from backboardd */
        client = create_with_type ? create_with_type(0, 1, 0) : create(0);
        if (!client) {
            usleep(250000);
        }
    }
    schedule(client, CFRunLoopGetCurrent(), mode);
    register_callback(client, on_event, 0, 0);
    printf("Bodo: HID up after %.1f s; press a volume button within %.0f s to stay in iOS\n",
           CFAbsoluteTimeGetCurrent() - start, window);

    const double listen = CFAbsoluteTimeGetCurrent();
    while (!pressed && CFAbsoluteTimeGetCurrent() - listen < window) {
        CFRunLoopRunInMode(mode, 0.25, 1);
    }
    if (verbose) {
        printf("Bodo: using %s\n", create_with_type ? "CreateWithType(monitor)" : "Create");
    }
    return pressed ? 0 : 1;
}
