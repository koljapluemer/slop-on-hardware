/*
 * Schedule a wake before the iOS-to-Linux handoff. These declarations are
 * the CoreFoundation and IOKit C interfaces used on the 32-bit iPad.
 */
typedef const struct __CFDate *CFDateRef;
typedef const struct __CFString *CFStringRef;

extern double CFAbsoluteTimeGetCurrent(void);
extern CFDateRef CFDateCreate(const void *allocator, double time);
extern CFStringRef CFStringCreateWithCString(const void *allocator,
                                             const char *text, unsigned encoding);
extern void CFRelease(const void *object);
extern int IOPMSchedulePowerEvent(CFDateRef date, CFStringRef identifier,
                                  CFStringRef type);
extern int printf(const char *format, ...);
extern int atoi(const char *text);

/* Usage: bodo-wake [SECONDS], default 30 */
int main(int argc, char **argv)
{
    const unsigned utf8 = 0x08000100;
    const unsigned delay = argc > 1 && atoi(argv[1]) > 0 ? (unsigned)atoi(argv[1]) : 30;
    CFDateRef date = CFDateCreate(0, CFAbsoluteTimeGetCurrent() + delay);
    CFStringRef identifier = CFStringCreateWithCString(0, "Bodo Linux handoff", utf8);
    CFStringRef type = CFStringCreateWithCString(0, "wake", utf8);
    int status = 1;

    if (date && identifier && type) {
        status = IOPMSchedulePowerEvent(date, identifier, type);
        if (status == 0) {
            printf("Bodo: wake scheduled in %u seconds\n", delay);
        } else {
            printf("Bodo: iOS rejected the wake request (0x%08x)\n", (unsigned)status);
        }
    } else {
        printf("Bodo: could not construct the wake request\n");
    }

    if (type) CFRelease(type);
    if (identifier) CFRelease(identifier);
    if (date) CFRelease(date);
    return status != 0;
}
