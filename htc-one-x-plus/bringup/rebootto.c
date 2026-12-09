/* rebootto ARG: sync, then reboot with ARG as the reboot reason ("recovery", "bootloader").
 * Freestanding (no libc): static glibc refuses kernels older than 3.2, and this one is 3.1.10.
 * Build: arm-linux-gnueabi-gcc -static -nostdlib -ffreestanding -Os -s -o rebootto rebootto.c */
static long sys(long n, long a, long b, long c, long d) {
    register long r7 __asm__("r7") = n, r0 __asm__("r0") = a, r1 __asm__("r1") = b,
                  r2 __asm__("r2") = c, r3 __asm__("r3") = d;
    __asm__ volatile("svc 0" : "+r"(r0) : "r"(r7), "r"(r1), "r"(r2), "r"(r3) : "memory");
    return r0;
}
__attribute__((used)) void main_(long *sp) {
    long argc = sp[0];
    char *arg = argc > 1 ? (char *)sp[2] : 0;
    sys(36, 0, 0, 0, 0);                                     /* sync */
    sys(88, 0xfee1dead, 672274793, arg ? 0xa1b2c3d4 : 0x01234567, (long)arg); /* reboot */
    sys(1, 1, 0, 0, 0);                                      /* exit(1) if reboot failed */
}
__attribute__((naked, noreturn)) void _start(void) {
    __asm__ volatile("mov r0, sp\n bl main_\n" ::: "memory");
    __builtin_unreachable();
}
