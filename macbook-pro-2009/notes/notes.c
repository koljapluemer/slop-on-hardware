// notes: one plain-text file, sepia page, nothing else.
// Draws straight to /dev/fb0, reads keys from the tty in raw mode.
//
//   notes FILE            edit FILE (autosaves ~1 s after you stop typing)
//   notes -n              no storage: edit in RAM, show a warning
//   notes --shot OUT.ppm FILE   render FILE to a 1280x800 image and exit (for testing)
//
// Keys: arrows, Home/End (fn+arrows), PgUp/PgDn, Backspace, fn+Backspace (delete),
//       Alt+Backspace / Ctrl+W (delete word), Ctrl+S (save), Ctrl+Q (save and power off).

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/fb.h>
#include <linux/kd.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <termios.h>
#include <unistd.h>

#define STB_TRUETYPE_IMPLEMENTATION
#define STBTT_STATIC
#include "stb_truetype.h"

#ifndef FONT_PATH
#error "build with -DFONT_PATH='\"/path/to/font.ttf\"'"
#endif
__asm__(".section .rodata\n.global font_ttf\nfont_ttf:\n.incbin \"" FONT_PATH "\"\n.previous\n");
extern const unsigned char font_ttf[];

// ---- look -------------------------------------------------------------------
#define FONT_PX   30
#define LINE_MUL  1.6f
#define COL_MAX   740   // text column width in px
#define BG        0xF3EAD3
#define FG        0x2B2520
#define MUTED     0xA89880

// ---- framebuffer ------------------------------------------------------------
static int W, H;
static uint32_t *back;               // XRGB8888 back buffer, W*H
static uint8_t *fbmem; static int fbstride, fbbpp;
static struct fb_var_screeninfo vinfo;

static uint32_t to_fb(uint32_t rgb) {
    uint32_t r = rgb >> 16 & 255, g = rgb >> 8 & 255, b = rgb & 255;
    return r << vinfo.red.offset | g << vinfo.green.offset | b << vinfo.blue.offset;
}

static void present(void) {
    for (int y = 0; y < H; y++) {
        uint32_t *dst = (uint32_t *)(fbmem + (size_t)y * fbstride);
        uint32_t *src = back + (size_t)y * W;
        if (vinfo.red.offset == 16 && vinfo.green.offset == 8 && vinfo.blue.offset == 0)
            memcpy(dst, src, W * 4);
        else
            for (int x = 0; x < W; x++) dst[x] = to_fb(src[x]);
    }
}

// ---- font -------------------------------------------------------------------
static stbtt_fontinfo font;
static float scale; static int ascent, descent, lineh;

typedef struct { int idx, w, h, xo, yo; float adv; unsigned char *bmp; char ok; } Glyph;
#define NCACHE 0x3000
static Glyph cache[NCACHE], other;

static Glyph *glyph(uint32_t cp) {
    Glyph *g = cp < NCACHE ? &cache[cp] : &other;
    if (g->ok && cp < NCACHE) return g;
    if (g == &other && other.bmp) { stbtt_FreeBitmap(other.bmp, NULL); other.bmp = NULL; }
    int idx = stbtt_FindGlyphIndex(&font, cp);
    if (!idx) idx = stbtt_FindGlyphIndex(&font, '?');
    int adv, lsb;
    stbtt_GetGlyphHMetrics(&font, idx, &adv, &lsb);
    g->idx = idx; g->adv = adv * scale;
    g->bmp = stbtt_GetGlyphBitmap(&font, scale, scale, idx, &g->w, &g->h, &g->xo, &g->yo);
    g->ok = 1;
    return g;
}

static float kern(uint32_t a, uint32_t b) {
    if (!a) return 0;
    return stbtt_GetGlyphKernAdvance(&font, glyph(a)->idx, glyph(b)->idx) * scale;
}

static void draw_glyph(Glyph *g, int x, int y, uint32_t col) {
    int r = col >> 16 & 255, gg = col >> 8 & 255, b = col & 255;
    for (int j = 0; j < g->h; j++) {
        int py = y + g->yo + j;
        if (py < 0 || py >= H) continue;
        for (int i = 0; i < g->w; i++) {
            int px = x + g->xo + i;
            int a = g->bmp[j * g->w + i];
            if (!a || px < 0 || px >= W) continue;
            uint32_t *d = &back[py * W + px];
            int dr = *d >> 16 & 255, dg = *d >> 8 & 255, db = *d & 255;
            dr += (r - dr) * a / 255; dg += (gg - dg) * a / 255; db += (b - db) * a / 255;
            *d = dr << 16 | dg << 8 | db;
        }
    }
}

// ---- text -------------------------------------------------------------------
static char *t; static size_t n, cap, cur;
static int dirty;
static float goalx = -1;

static size_t dec(size_t i, uint32_t *cp) {
    unsigned char c = t[i];
    int len = c < 0x80 ? 1 : (c >> 5) == 6 ? 2 : (c >> 4) == 14 ? 3 : (c >> 3) == 30 ? 4 : 0;
    if (!len || i + len > n) { *cp = 0xFFFD; return 1; }
    uint32_t v = len == 1 ? c : c & (0x7F >> len);
    for (int k = 1; k < len; k++) {
        if ((t[i + k] & 0xC0) != 0x80) { *cp = 0xFFFD; return 1; }
        v = v << 6 | (t[i + k] & 0x3F);
    }
    *cp = v;
    return len;
}

static size_t prev_char(size_t i) {
    if (!i) return 0;
    i--;
    while (i && (t[i] & 0xC0) == 0x80) i--;
    return i;
}

static void insert(const char *s, size_t len) {
    if (n + len > cap) { cap = (n + len) * 2 + 4096; t = realloc(t, cap); }
    memmove(t + cur + len, t + cur, n - cur);
    memcpy(t + cur, s, len);
    n += len; cur += len; dirty = 1; goalx = -1;
}

static void erase(size_t a, size_t b) {
    if (a >= b) return;
    memmove(t + a, t + b, n - b);
    n -= b - a; cur = a; dirty = 1; goalx = -1;
}

// ---- layout -----------------------------------------------------------------
static size_t *ls; static int nl, lcap;   // ls[k] = byte offset where visual line k starts
static int colw, left, top, vis, scroll;

static void push_line(size_t s) {
    if (nl == lcap) { lcap = lcap * 2 + 256; ls = realloc(ls, lcap * sizeof *ls); }
    ls[nl++] = s;
}

static float measure(size_t a, size_t b) {
    float x = 0; uint32_t cp, prev = 0;
    for (size_t i = a; i < b; ) { i += dec(i, &cp); x += kern(prev, cp) + glyph(cp)->adv; prev = cp; }
    return x;
}

static void layout(void) {
    nl = 0;
    size_t start = 0, brk = 0, i = 0;   // brk: offset just after the last space on this line
    float x = 0; uint32_t cp, prev = 0;
    while (i < n) {
        size_t len = dec(i, &cp);
        if (cp == '\n') { push_line(start); i += len; start = i; x = 0; brk = 0; prev = 0; continue; }
        float a = kern(prev, cp) + glyph(cp)->adv;
        if (x + a > colw && i > start && cp != ' ') {
            push_line(start);
            start = brk > start ? brk : i;
            brk = 0;
            x = measure(start, i);
            prev = 0;
            if (start < i) dec(prev_char(i), &prev);
            continue;
        }
        x += a; prev = cp; i += len;
        if (cp == ' ') brk = i;
    }
    push_line(start);
}

static size_t line_end(int k) { return k + 1 < nl ? ls[k + 1] : n; }

static int line_of(size_t p) {
    int lo = 0, hi = nl - 1;
    while (lo < hi) { int m = (lo + hi + 1) / 2; if (ls[m] <= p) lo = m; else hi = m - 1; }
    return lo;
}

// last cursor position that still displays on line k
static size_t line_limit(int k) {
    size_t s = ls[k], e = line_end(k);
    if (e > s && t[e - 1] == '\n') return e - 1;
    if (k + 1 < nl) return prev_char(e);   // soft wrap: e itself shows on the next line
    return e;
}

static size_t pos_at_x(int k, float gx) {
    size_t i = ls[k], lim = line_limit(k);
    float x = 0; uint32_t cp, prev = 0;
    while (i < lim) {
        size_t len = dec(i, &cp);
        float a = kern(prev, cp) + glyph(cp)->adv;
        if (x + a / 2 > gx) break;
        x += a; prev = cp; i += len;
    }
    return i;
}

// ---- drawing ----------------------------------------------------------------
static const char *notice;   // shown muted at the top, e.g. when not saving

static void fill(int x0, int y0, int w, int h, uint32_t c) {
    for (int y = y0; y < y0 + h; y++)
        if (y >= 0 && y < H)
            for (int x = x0; x < x0 + w; x++)
                if (x >= 0 && x < W) back[y * W + x] = c;
}

static void draw_text(const char *s, size_t a, size_t b, int x0, int base, uint32_t col) {
    char *save_t = t; size_t save_n = n;
    t = (char *)s; n = b;
    float x = x0; uint32_t cp, prev = 0;
    for (size_t i = a; i < b; ) {
        i += dec(i, &cp);
        if (cp == '\n') break;
        x += kern(prev, cp);
        Glyph *g = glyph(cp);
        if (cp != ' ') draw_glyph(g, (int)(x + 0.5f), base, col);
        x += g->adv; prev = cp;
    }
    t = save_t; n = save_n;
}

static void render(void) {
    layout();
    int cl = line_of(cur);
    if (cl < scroll) scroll = cl;
    if (cl >= scroll + vis) scroll = cl - vis + 1;

    for (int i = 0; i < W * H; i++) back[i] = BG;
    if (notice) draw_text(notice, 0, strlen(notice), left, top / 2 + ascent / 2, MUTED);
    for (int k = scroll; k < nl && k < scroll + vis; k++)
        draw_text(t, ls[k], line_end(k), left, top + (k - scroll) * lineh + ascent, FG);

    int cx = left + (int)(measure(ls[cl], cur) + 0.5f);
    int cy = top + (cl - scroll) * lineh;
    fill(cx - 1, cy - 2, 2, ascent - descent + 4, FG);
}

// ---- file -------------------------------------------------------------------
static const char *path;

static int save(void) {
    if (!path) return -1;
    char tmp[4096];
    snprintf(tmp, sizeof tmp, "%s.tmp", path);
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) goto fail;
    for (size_t off = 0; off < n; ) {
        ssize_t w = write(fd, t + off, n - off);
        if (w < 0) { if (errno == EINTR) continue; close(fd); goto fail; }
        off += w;
    }
    if (fsync(fd) || close(fd) || rename(tmp, path)) goto fail;
    char dir[4096]; snprintf(dir, sizeof dir, "%s", path);
    char *sl = strrchr(dir, '/');
    if (sl) { *sl = 0; int d = open(sl == dir ? "/" : dir, O_RDONLY); if (d >= 0) { fsync(d); close(d); } }
    dirty = 0; notice = NULL;
    return 0;
fail:
    notice = "could not save";
    return -1;
}

static void load(const char *p) {
    int fd = open(p, O_RDONLY);
    if (fd < 0) return;
    struct stat st; fstat(fd, &st);
    cap = st.st_size + 4096; t = realloc(t, cap);
    ssize_t r;
    while ((r = read(fd, t + n, cap - n)) > 0) { n += r; if (n == cap) { cap *= 2; t = realloc(t, cap); } }
    close(fd);
    cur = n;
}

// ---- setup ------------------------------------------------------------------
static void setup_metrics(void) {
    stbtt_InitFont(&font, font_ttf, stbtt_GetFontOffsetForIndex(font_ttf, 0));
    scale = stbtt_ScaleForPixelHeight(&font, FONT_PX);
    int a, d, g; stbtt_GetFontVMetrics(&font, &a, &d, &g);
    ascent = a * scale; descent = d * scale;
    lineh = FONT_PX * LINE_MUL;
    colw = W - 120 < COL_MAX ? W - 120 : COL_MAX;
    left = (W - colw) / 2;
    top = H / 9;
    vis = (H - 2 * top) / lineh;
    if (vis < 1) vis = 1;
}

static int shot(const char *out, const char *in) {
    W = 1280; H = 800;
    back = malloc((size_t)W * H * 4);
    setup_metrics(); load(in); render();
    FILE *f = fopen(out, "wb");
    if (!f) return 1;
    fprintf(f, "P6\n%d %d\n255\n", W, H);
    for (int i = 0; i < W * H; i++) { uint32_t p = back[i]; fputc(p >> 16 & 255, f); fputc(p >> 8 & 255, f); fputc(p & 255, f); }
    return fclose(f) != 0;
}

static int tty = -1;
static struct termios saved_tio;
static volatile sig_atomic_t quit;
static void on_term(int s) { (void)s; quit = 1; }

static void restore(void) {
    if (tty < 0) return;
    ioctl(tty, KDSETMODE, KD_TEXT);
    tcsetattr(tty, TCSAFLUSH, &saved_tio);
}

// ---- keys -------------------------------------------------------------------
static void move_vert(int dl) {
    int cl = line_of(cur);
    if (goalx < 0) goalx = measure(ls[cl], cur);
    int k = cl + dl;
    float g = goalx;
    if (k < 0) cur = 0;
    else if (k >= nl) cur = n;
    else cur = pos_at_x(k, g);
    goalx = g;
}

static void delete_word_back(void) {
    size_t e = cur, p = cur;
    while (p && (t[p - 1] == ' ' || t[p - 1] == '\n')) p--;
    while (p && t[p - 1] != ' ' && t[p - 1] != '\n') p--;
    erase(p, e);
}

// returns 1 to quit
static int handle(const unsigned char *b, int len) {
    for (int i = 0; i < len; i++) {
        unsigned char c = b[i];
        if (c == 0x1b) {
            if (i + 1 < len && b[i + 1] == 0x7f) { delete_word_back(); i++; continue; }
            if (i + 1 >= len || (b[i + 1] != '[' && b[i + 1] != 'O')) continue;
            i += 2;
            if (i < len && b[i] == '[') { i++; continue; }   // console F1-F5: ESC [ [ X
            int num = 0;
            while (i < len && ((b[i] >= '0' && b[i] <= '9') || b[i] == ';')) {
                if (b[i] != ';') num = num * 10 + (b[i] - '0'); else num = 0;
                i++;
            }
            if (i >= len) break;
            char f = b[i];
            layout();   // earlier bytes of this read may have edited the text
            int cl = line_of(cur);
            if (f == 'A') move_vert(-1);
            else if (f == 'B') move_vert(1);
            else if (f == 'C') { if (cur < n) { uint32_t cp; cur += dec(cur, &cp); } goalx = -1; }
            else if (f == 'D') { cur = prev_char(cur); goalx = -1; }
            else if (f == 'H' || (f == '~' && (num == 1 || num == 7))) { cur = ls[cl]; goalx = -1; }
            else if (f == 'F' || (f == '~' && (num == 4 || num == 8))) { cur = line_limit(cl); goalx = -1; }
            else if (f == '~' && num == 3) { if (cur < n) { uint32_t cp; size_t l = dec(cur, &cp); erase(cur, cur + l); } }
            else if (f == '~' && num == 5) move_vert(-vis + 1);
            else if (f == '~' && num == 6) move_vert(vis - 1);
            continue;
        }
        if (c == 0x7f || c == 0x08) { if (cur) erase(prev_char(cur), cur); continue; }
        if (c == '\r' || c == '\n') { insert("\n", 1); continue; }
        if (c == '\t') { insert("    ", 4); continue; }
        if (c == 0x13) { save(); continue; }          // Ctrl+S
        if (c == 0x17) { delete_word_back(); continue; }  // Ctrl+W
        if (c == 0x11) return 1;                       // Ctrl+Q
        if (c < 0x20) continue;
        insert((const char *)&c, 1);
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 4 && !strcmp(argv[1], "--shot")) return shot(argv[2], argv[3]);
    if (argc != 2) { fprintf(stderr, "usage: notes FILE | notes -n | notes --shot OUT.ppm FILE\n"); return 2; }
    if (strcmp(argv[1], "-n")) { path = argv[1]; load(path); }
    else notice = "no storage found \xe2\x80\x94 nothing you write here is saved";

    int fb = open("/dev/fb0", O_RDWR);
    struct fb_fix_screeninfo finfo;
    if (fb < 0 || ioctl(fb, FBIOGET_VSCREENINFO, &vinfo) || ioctl(fb, FBIOGET_FSCREENINFO, &finfo)) {
        perror("/dev/fb0"); return 1;
    }
    // With `quiet`, fbcon defers its takeover and nobody has set a mode yet; setting the
    // current one makes DRM's fbdev emulation actually scan out what we draw.
    vinfo.activate = FB_ACTIVATE_NOW | FB_ACTIVATE_FORCE;
    ioctl(fb, FBIOPUT_VSCREENINFO, &vinfo);
    W = vinfo.xres; H = vinfo.yres; fbstride = finfo.line_length; fbbpp = vinfo.bits_per_pixel;
    if (fbbpp != 32) { fprintf(stderr, "need 32 bpp, got %d\n", fbbpp); return 1; }
    fbmem = mmap(NULL, (size_t)fbstride * H, PROT_READ | PROT_WRITE, MAP_SHARED, fb, 0);
    if (fbmem == MAP_FAILED) { perror("mmap fb"); return 1; }
    back = malloc((size_t)W * H * 4);
    setup_metrics();

    tty = open("/dev/tty", O_RDWR);
    if (tty < 0) tty = 0;
    tcgetattr(tty, &saved_tio);
    struct termios tio = saved_tio;
    tio.c_iflag &= ~(IGNBRK | BRKINT | ICRNL | INLCR | IXON | IXOFF | ISTRIP);
    tio.c_lflag &= ~(ECHO | ICANON | ISIG | IEXTEN);
    tio.c_cc[VMIN] = 1; tio.c_cc[VTIME] = 0;
    tcsetattr(tty, TCSAFLUSH, &tio);
    ioctl(tty, KDSETMODE, KD_GRAPHICS);
    atexit(restore);
    signal(SIGTERM, on_term); signal(SIGHUP, on_term);

    render(); present();
    while (!quit) {
        struct pollfd p = { .fd = tty, .events = POLLIN };
        int r = poll(&p, 1, 1000);
        if (r < 0) { if (errno == EINTR) continue; break; }
        if (r == 0) { if (dirty && path) { save(); render(); present(); } continue; }
        unsigned char buf[512];
        ssize_t len = read(tty, buf, 256);
        if (len <= 0) continue;
        // a lone ESC byte may be followed by the rest of its sequence a moment later
        if (buf[len - 1] == 0x1b || (len >= 2 && buf[len - 2] == 0x1b)) {
            struct pollfd q = { .fd = tty, .events = POLLIN };
            if (poll(&q, 1, 30) > 0) { ssize_t more = read(tty, buf + len, 256); if (more > 0) len += more; }
        }
        if (handle(buf, len)) break;
        render(); present();
    }
    if (path && dirty) save();
    return 0;
}
