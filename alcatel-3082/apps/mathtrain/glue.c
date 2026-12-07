// fpdoom hooks needed by both loader stages
#include <stdint.h>
#include "syscode.h"

void lcd_appinit(void) {
	struct sys_display *disp = &sys_data.display;
	disp->w2 = disp->w1;
	disp->h2 = disp->h1;
}

void keytrn_init(void) {
	uint8_t keymap[64];
	int i, j;
	sys_getkeymap(keymap);
	for (j = 0; j < 2; j++)
	for (i = 0; i < 64; i++)
		sys_data.keytrn[j][i] = keymap[i] | j << 15;
}
