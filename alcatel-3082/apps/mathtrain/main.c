// Mental arithmetic trainer for fpdoom (UMS9117 / T117 feature phones).
// Adaptive difficulty (staircase aiming at ~75% correct), 20 s per exercise,
// answers typed on the number keys. State lives in RAM only.
//
// Keys: 0-9 type, * / soft keys delete, # / centre / dial submit early.
// An answer auto-submits once it has as many digits as the right answer.
// Closing the lid pauses the clock; after opening, it resumes with the first key
// (which counts as normal input).
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include "syscode.h"

#define X(num, name) KEYPAD_##name = num,
enum { KEYPAD_ENUM(X) };
#undef X

// printf goes over USB to libc_server and blocks forever once the cable is out,
// so per-exercise logging is only on with the "log" argument (tethered runs).
static int log_on;
#define LOG(...) do { if (log_on) printf(__VA_ARGS__); } while (0)

#define TIME_LIMIT_MS 20000
#define FB_RIGHT_MS 900
#define FB_WRONG_MS 2500

/* ---------- 5x7 font ---------- */

typedef struct { char c; uint8_t row[7]; } glyph_t;

#define B(a,b,c,d,e,f,g) { 0b##a, 0b##b, 0b##c, 0b##d, 0b##e, 0b##f, 0b##g }
static const glyph_t font[] = {
	{ '0', B(01110,10001,10011,10101,11001,10001,01110) },
	{ '1', B(00100,01100,00100,00100,00100,00100,01110) },
	{ '2', B(01110,10001,00001,00010,00100,01000,11111) },
	{ '3', B(11111,00010,00100,00010,00001,10001,01110) },
	{ '4', B(00010,00110,01010,10010,11111,00010,00010) },
	{ '5', B(11111,10000,11110,00001,00001,10001,01110) },
	{ '6', B(00110,01000,10000,11110,10001,10001,01110) },
	{ '7', B(11111,00001,00010,00100,01000,01000,01000) },
	{ '8', B(01110,10001,10001,01110,10001,10001,01110) },
	{ '9', B(01110,10001,10001,01111,00001,00010,01100) },
	{ '+', B(00000,00100,00100,11111,00100,00100,00000) },
	{ '-', B(00000,00000,00000,11111,00000,00000,00000) },
	{ 'x', B(00000,10001,01010,00100,01010,10001,00000) },
	{ '=', B(00000,00000,11111,00000,11111,00000,00000) },
	{ '?', B(01110,10001,00001,00010,00100,00000,00100) },
	{ '%', B(11001,11010,00010,00100,01000,01011,10011) },
	{ ':', B(00000,01100,01100,00000,01100,01100,00000) },
	{ '.', B(00000,00000,00000,00000,00000,01100,01100) },
	{ '/', B(00001,00001,00010,00100,01000,10000,10000) },
	{ '_', B(00000,00000,00000,00000,00000,00000,11111) },
	{ 'V', B(10001,10001,10001,10001,10001,01010,00100) },
	{ 'r', B(00001,00001,00010,00010,10100,01100,00100) }, // radical sign
	{ 'A', B(01110,10001,10001,11111,10001,10001,10001) },
	{ 'B', B(11110,10001,10001,11110,10001,10001,11110) },
	{ 'C', B(01110,10001,10000,10000,10000,10001,01110) },
	{ 'D', B(11100,10010,10001,10001,10001,10010,11100) },
	{ 'E', B(11111,10000,10000,11110,10000,10000,11111) },
	{ 'F', B(11111,10000,10000,11110,10000,10000,10000) },
	{ 'G', B(01110,10001,10000,10111,10001,10001,01111) },
	{ 'H', B(10001,10001,10001,11111,10001,10001,10001) },
	{ 'I', B(01110,00100,00100,00100,00100,00100,01110) },
	{ 'K', B(10001,10010,10100,11000,10100,10010,10001) },
	{ 'L', B(10000,10000,10000,10000,10000,10000,11111) },
	{ 'M', B(10001,11011,10101,10101,10001,10001,10001) },
	{ 'N', B(10001,10001,11001,10101,10011,10001,10001) },
	{ 'O', B(01110,10001,10001,10001,10001,10001,01110) },
	{ 'P', B(11110,10001,10001,11110,10000,10000,10000) },
	{ 'R', B(11110,10001,10001,11110,10100,10010,10001) },
	{ 'S', B(01111,10000,10000,01110,00001,00001,11110) },
	{ 'T', B(11111,00100,00100,00100,00100,00100,00100) },
	{ 'U', B(10001,10001,10001,10001,10001,10001,01110) },
	{ 'W', B(10001,10001,10001,10101,10101,10101,01010) },
	{ 'Y', B(10001,10001,01010,00100,00100,00100,00100) },
};
#undef B

static const uint8_t *glyph(char c) {
	unsigned i;
	for (i = 0; i < sizeof(font) / sizeof(*font); i++)
		if (font[i].c == c) return font[i].row;
	return NULL;
}

/* ---------- drawing ---------- */

#define RGB(r, g, b) (uint16_t)(((r) >> 3) << 11 | ((g) >> 2) << 5 | ((b) >> 3))
#define C_BG     RGB(0, 0, 0)
#define C_TEXT   RGB(255, 255, 255)
#define C_DIM    RGB(120, 120, 120)
#define C_GOOD   RGB(40, 220, 60)
#define C_BAD    RGB(240, 50, 40)
#define C_BAR    RGB(60, 140, 255)
#define C_WARN   RGB(255, 170, 0)

static uint16_t *fb;
static int fb_w, fb_h;

static void fill_rect(int x, int y, int w, int h, uint16_t c) {
	int i, j;
	if (x < 0) w += x, x = 0;
	if (y < 0) h += y, y = 0;
	if (x + w > fb_w) w = fb_w - x;
	if (y + h > fb_h) h = fb_h - y;
	for (j = 0; j < h; j++) {
		uint16_t *p = fb + (y + j) * fb_w + x;
		for (i = 0; i < w; i++) p[i] = c;
	}
}

// character cell: 6 x 8 font pixels (5x7 glyph + spacing)
static int text_width(const char *s, int scale) {
	return (int)strlen(s) * 6 * scale - scale;
}

static void draw_text(int x, int y, const char *s, int scale, uint16_t c) {
	for (; *s; s++, x += 6 * scale) {
		const uint8_t *g = glyph(*s);
		int row, col;
		if (!g) continue;
		for (row = 0; row < 7; row++)
		for (col = 0; col < 5; col++)
			if (g[row] >> (4 - col) & 1)
				fill_rect(x + col * scale, y + row * scale, scale, scale, c);
	}
}

static void draw_text_c(int y, const char *s, int scale, uint16_t c) {
	draw_text((fb_w - text_width(s, scale)) / 2, y, s, scale, c);
}

/* ---------- random ---------- */

static uint32_t rng_state = 0x9e3779b9;

static uint32_t rng(void) {
	uint32_t x = rng_state;
	x ^= x << 13; x ^= x >> 17; x ^= x << 5;
	return rng_state = x;
}

static void rng_mix(uint32_t v) {
	rng_state ^= v * 0x85ebca6b;
	if (!rng_state) rng_state = 1;
	rng();
}

static int rnd(int lo, int hi) { return lo + (int)(rng() % (uint32_t)(hi - lo + 1)); }

/* ---------- exercises ---------- */

typedef struct {
	char text[16];  // e.g. "47+8", "r144" (r = square root)
	int answer;
	int level;
} exercise_t;

enum { OP_ADD, OP_SUB, OP_MUL, OP_SQRT };

// difficulty ladder, easiest first
static const struct { uint8_t op; int16_t a_lo, a_hi, b_lo, b_hi; } levels[] = {
	{ OP_ADD,    1,    9,    1,    9 }, //  0: 1 + 1 digit
	{ OP_MUL,    2,    5,    2,    9 }, //  1: small times table
	{ OP_ADD,   10,   99,    2,    9 }, //  2: 2 + 1 digit
	{ OP_SUB,   11,   99,    2,    9 }, //  3: 2 - 1 digit
	{ OP_MUL,    2,    9,    2,    9 }, //  4: full times table
	{ OP_ADD,   11,   99,   11,   99 }, //  5: 2 + 2 digit
	{ OP_SUB,   30,   99,   11,   99 }, //  6: 2 - 2 digit (b < a)
	{ OP_MUL,   11,   99,    2,    9 }, //  7: 2 x 1 digit
	{ OP_SQRT,   2,   15,    0,    0 }, //  8: sqrt up to 225
	{ OP_ADD,  100,  999,   11,   99 }, //  9: 3 + 2 digit
	{ OP_MUL,   11,   19,   11,   19 }, // 10: teens x teens
	{ OP_ADD,  100,  999,  100,  999 }, // 11: 3 + 3 digit
	{ OP_SUB,  200,  999,  100,  999 }, // 12: 3 - 3 digit (b < a)
	{ OP_SQRT,  10,   32,    0,    0 }, // 13: sqrt up to 1024
	{ OP_MUL,   11,   99,   11,   99 }, // 14: 2 x 2 digit
	{ OP_ADD, 1000, 9999,  100,  999 }, // 15: 4 + 3 digit
	{ OP_MUL,  101,  999,    2,    9 }, // 16: 3 x 1 digit
	{ OP_ADD, 1000, 9999, 1000, 9999 }, // 17: 4 + 4 digit
	{ OP_SQRT,  32,   99,    0,    0 }, // 18: sqrt up to 9801
	{ OP_MUL,  101,  999,   11,   99 }, // 19: 3 x 2 digit
	{ OP_MUL,  101,  999,  101,  999 }, // 20: 3 x 3 digit
};
#define NLEVELS (int)(sizeof(levels) / sizeof(*levels))

static void make_exercise(exercise_t *e, int level) {
	int a, b, op = levels[level].op;
	a = rnd(levels[level].a_lo, levels[level].a_hi);
	b = op == OP_SQRT ? 0 : rnd(levels[level].b_lo, levels[level].b_hi);
	e->level = level;
	switch (op) {
	case OP_ADD:
		if (rng() & 1) { int t = a; a = b; b = t; }
		e->answer = a + b;
		sprintf(e->text, "%d+%d", a, b);
		break;
	case OP_SUB:
		if (b >= a) b = rnd(levels[level].b_lo, a - 1);
		e->answer = a - b;
		sprintf(e->text, "%d-%d", a, b);
		break;
	case OP_MUL:
		if (rng() & 1) { int t = a; a = b; b = t; }
		e->answer = a * b;
		sprintf(e->text, "%dx%d", a, b);
		break;
	default: // OP_SQRT
		e->answer = a;
		sprintf(e->text, "r%d", a * a);
		break;
	}
}

/* ---------- adaptive difficulty ----------
 * skill is in 1/100 levels. Success moves it up by step/4, failure down by
 * 3*step/4: the walk settles where p * up == (1 - p) * down, i.e. p = 75%.
 * The step starts large (find the level quickly) and shrinks to a floor. */

static int skill = 0, step = 400;
static uint8_t history[20];
static int hist_n = 0, hist_pos = 0, total = 0, total_ok = 0, streak = 0;

static int pick_level(void) {
	int base = skill / 100, frac = skill % 100;
	if (base < NLEVELS - 1 && rnd(0, 99) < frac) base++;
	return base;
}

static void record(int ok) {
	int max = (NLEVELS - 1) * 100;
	if (ok) skill += step / 4, streak++;
	else skill -= step * 3 / 4, streak = 0;
	if (skill < 0) skill = 0;
	if (skill > max) skill = max;
	step = step * 9 / 10;
	if (step < 40) step = 40;
	history[hist_pos] = ok;
	hist_pos = (hist_pos + 1) % 20;
	if (hist_n < 20) hist_n++;
	total++; total_ok += ok;
}

static int recent_rate(void) {
	int i, n = 0;
	for (i = 0; i < hist_n; i++) n += history[i];
	return hist_n ? n * 100 / hist_n : 0;
}

/* ---------- screen ---------- */

enum { ST_ASK, ST_FEEDBACK };

static exercise_t ex;
static char input[8];
static int state, last_ok, timed_out;
static uint32_t t_start, t_feedback;

static void draw_exercise(int y, int scale) {
	const char *s = ex.text;
	if (*s == 'r') {
		// radical sign + number with an overline
		int w = text_width(s, scale);
		int x = (fb_w - w) / 2;
		draw_text(x, y, "r", scale, C_TEXT);
		draw_text(x + 6 * scale, y, s + 1, scale, C_TEXT);
		fill_rect(x + 5 * scale, y - scale, w - 5 * scale, scale, C_TEXT);
	} else {
		draw_text_c(y, s, scale, C_TEXT);
	}
}

static void redraw(uint32_t now) {
	char buf[32];
	int scale = 5, n = (int)strlen(ex.text);
	fill_rect(0, 0, fb_w, fb_h, C_BG);

	// status line
	sprintf(buf, "LV %d.%02d", skill / 100, skill % 100);
	draw_text(6, 6, buf, 2, C_DIM);
	sprintf(buf, "%d%%", recent_rate());
	draw_text(fb_w - 6 - text_width(buf, 2), 6, buf, 2, C_DIM);

	// time bar
	{
		uint32_t el = state == ST_ASK ? now - t_start : TIME_LIMIT_MS;
		int left = el >= TIME_LIMIT_MS ? 0 : (int)(TIME_LIMIT_MS - el);
		int w = (fb_w - 12) * left / TIME_LIMIT_MS;
		fill_rect(6, 30, fb_w - 12, 8, RGB(30, 30, 30));
		fill_rect(6, 30, w, 8, left < 5000 ? C_WARN : C_BAR);
	}

	while (scale > 2 && text_width(ex.text, scale) > fb_w - 12) scale--;
	(void)n;
	draw_exercise(fb_h * 28 / 100, scale);
	draw_text_c(fb_h * 28 / 100 + 9 * scale, "=", 3, C_DIM);

	if (state == ST_ASK) {
		sprintf(buf, "%s_", input);
		draw_text_c(fb_h * 55 / 100, buf, 5, C_TEXT);
	} else {
		draw_text_c(fb_h * 55 / 100, input[0] ? input : "-", 5,
				last_ok ? C_GOOD : C_BAD);
		if (last_ok) {
			draw_text_c(fb_h * 74 / 100, "RIGHT", 3, C_GOOD);
		} else {
			sprintf(buf, "%d", ex.answer);
			draw_text_c(fb_h * 70 / 100, timed_out ? "TIME" : "WRONG", 3, C_BAD);
			draw_text_c(fb_h * 70 / 100 + 30, buf, 4, C_TEXT);
		}
	}

	sprintf(buf, "%d/%d", total_ok, total);
	draw_text(6, fb_h - 22, buf, 2, C_DIM);
	if (streak >= 3) {
		sprintf(buf, "x%d", streak);
		draw_text(fb_w - 6 - text_width(buf, 2), fb_h - 22, buf, 2, C_GOOD);
	}

	sys_start_refresh();
	sys_wait_refresh();
}

static void next_exercise(uint32_t now) {
	exercise_t e;
	do make_exercise(&e, pick_level());
	while (!strcmp(e.text, ex.text)); // no immediate repeat
	ex = e;
	input[0] = 0;
	state = ST_ASK;
	t_start = now;
}

static int digits(int v) {
	int n = 1;
	while (v >= 10) v /= 10, n++;
	return n;
}

static void finish(uint32_t now, int is_timeout) {
	int ok = !is_timeout && input[0] && atoi(input) == ex.answer;
	timed_out = is_timeout;
	last_ok = ok;
	record(ok);
	LOG("%-10s = %-7d input %-7s %s  lv %d  skill %d.%02d  rate %d%%\n",
			ex.text, ex.answer, input[0] ? input : "-",
			ok ? "ok" : is_timeout ? "TIMEOUT" : "wrong",
			ex.level, skill / 100, skill % 100, recent_rate());
	state = ST_FEEDBACK;
	t_feedback = now + (ok ? FB_RIGHT_MS : FB_WRONG_MS);
}

/* ---------- lid (flip) sensor: GPIO45, 1 = open, 0 = closed ---------- */

#define MEM4(a) (*(volatile uint32_t*)(a))
#define LID_BANK (0x40280000 + (45 >> 4 << 7))	// GPIO bank 2
#define LID_BIT (1u << (45 & 15))

static void lid_init(void) {
	MEM4(0x402e1000) = 8;	// APB enable: GPIO
	MEM4(LID_BANK + 4) |= LID_BIT;	// GPIO_DMSK
	MEM4(LID_BANK + 0x28) |= LID_BIT;	// GPIO_INEN
}

// debounced: the state only changes after 3 equal reads in a row
static int lid_open(void) {
	static int stable = 1, last = 1, cnt = 0;
	int v = !!(MEM4(LID_BANK) & LID_BIT);
	if (v != last) last = v, cnt = 0;
	else if (cnt < 3 && ++cnt == 3) stable = v;
	return stable;
}

// pause: closing the lid freezes the clock; after opening, the first key resumes
enum { RUN, PAUSE_CLOSED, PAUSE_OPEN };
static int paused = RUN;
static uint32_t t_pause;

/* ---------- fpdoom glue ---------- */

int main(int argc, char **argv) {
	struct sys_display *disp = &sys_data.display;
	uint8_t *mem;
	uint32_t now, last_draw = 0;
	int dirty = 1, open;

	fb_w = disp->w2; fb_h = disp->h2;
	mem = malloc(fb_w * fb_h * 2 + 31);
	if (!mem) return 1;
	fb = (uint16_t*)(mem + (-(intptr_t)mem & 31));
	sys_framebuffer(fb);
	sys_start();
	log_on = argc > 1 && !strcmp(argv[1], "log");
	lid_init();
	printf("mathtrain: %dx%d, %d levels%s\n", fb_w, fb_h, NLEVELS,
			log_on ? ", logging (keep USB in)" : ", no log (USB can be unplugged)");

	now = sys_timer_ms();
	rng_mix(now);
	ex.text[0] = 0;
	next_exercise(now);

	for (;;) {
		int key, type = sys_event(&key);
		now = sys_timer_ms();
		if (type == EVENT_QUIT) break;
		open = lid_open();
		if (paused == RUN && !open) {
			paused = PAUSE_CLOSED; t_pause = now; dirty = 1;
		} else if (paused == PAUSE_CLOSED && open) {
			paused = PAUSE_OPEN; dirty = 1;
		} else if (paused == PAUSE_OPEN && !open) {
			paused = PAUSE_CLOSED; dirty = 1;
		}
		if (paused == PAUSE_OPEN && type == EVENT_KEYDOWN) {
			uint32_t d = now - t_pause;	// shift the clocks by the paused time
			t_start += d; t_feedback += d;
			paused = RUN; dirty = 1;	// and handle the key as usual below
			LOG("resumed after %u s\n", (unsigned)(d / 1000));
		}
		if (paused != RUN) {
			if (type == EVENT_END && !dirty) sys_wait_ms(10);
		} else if (type == EVENT_KEYDOWN) {
			key &= 0x7fff;
			rng_mix(now ^ key << 16);
			if (state == ST_FEEDBACK) {
				next_exercise(now); // any key skips the feedback
			} else if (key >= KEYPAD_0 && key <= KEYPAD_9) {
				size_t n = strlen(input);
				if (n < 7) {
					input[n] = (char)key; input[n + 1] = 0;
					if ((int)n + 1 >= digits(ex.answer)) finish(now, 0);
				}
			} else if (key == KEYPAD_STAR || key == KEYPAD_LSOFT || key == KEYPAD_RSOFT) {
				size_t n = strlen(input);
				if (n) input[n - 1] = 0;
			} else if (key == KEYPAD_HASH || key == KEYPAD_CENTER || key == KEYPAD_DIAL) {
				if (input[0]) finish(now, 0);
			}
			dirty = 1;
		} else if (type == EVENT_END) {
			if (state == ST_ASK && now - t_start >= TIME_LIMIT_MS) {
				finish(now, 1); dirty = 1;
			} else if (state == ST_FEEDBACK && (int32_t)(now - t_feedback) >= 0) {
				next_exercise(now); dirty = 1;
			}
			if (!dirty && state == ST_ASK && now - last_draw >= 250) dirty = 1;
			if (!dirty) sys_wait_ms(10);
		}
		if (dirty) {
			redraw(paused != RUN ? t_pause : now);
			last_draw = now;
			dirty = 0;
		}
	}
	free(mem);
	return 0;
}
