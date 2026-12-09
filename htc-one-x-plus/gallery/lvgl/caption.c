#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>
#include "lvgl.h"

enum { WIDTH = 720, HEIGHT = 1280, DRAW_ROWS = 32 };
static lv_display_t *display;
static lv_indev_t *touch;
static lv_obj_t *screen, *field, *keyboard, *counter;
static lv_font_t *text_font;
static uint16_t draw_buffer[WIDTH * DRAW_ROWS];
static uint8_t *canvas;
static int max_chars;
static bool done;
static lv_indev_data_t pointer;

static uint32_t milliseconds(void)
{
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return (uint32_t)(time.tv_sec * 1000ULL + time.tv_nsec / 1000000);
}

static void flush(lv_display_t *disp, const lv_area_t *area, uint8_t *pixels)
{
    const uint16_t *src = (const uint16_t *)pixels;
    if (canvas) {
        for (int y = area->y1; y <= area->y2; y++) {
            uint8_t *dst = canvas + (y * WIDTH + area->x1) * 3;
            for (int x = area->x1; x <= area->x2; x++) {
                uint16_t rgb = *src++;
                uint8_t r = rgb >> 11, g = (rgb >> 5) & 63, b = rgb & 31;
                *dst++ = (r << 3) | (r >> 2);
                *dst++ = (g << 2) | (g >> 4);
                *dst++ = (b << 3) | (b >> 2);
            }
        }
    }
    lv_display_flush_ready(disp);
}

static void read_touch(lv_indev_t *device, lv_indev_data_t *data)
{
    (void)device;
    *data = pointer;
}

static void finish(lv_event_t *event)
{
    (void)event;
    done = true;
}

static void update_counter(lv_event_t *event)
{
    (void)event;
    unsigned chars = 0;
    for (const unsigned char *p = (const unsigned char *)lv_textarea_get_text(field); *p; p++) {
        if ((*p & 0xc0) != 0x80) chars++;
    }
    lv_label_set_text_fmt(counter, "%u / %d", chars, max_chars);
}

static void key_feedback(lv_event_t *event)
{
    (void)event;
    int motor = open("/sys/class/timed_output/vibrator/enable", O_WRONLY);
    if (motor >= 0) {
        (void)write(motor, "22", 2);
        close(motor);
    }
}

static const char *const lower[] = {
    "q","w","e","r","t","z","u","i","o","p","ü","\n",
    "a","s","d","f","g","h","j","k","l","ö","ä","\n",
    "ABC","y","x","c","v","b","n","m","ß",LV_SYMBOL_BACKSPACE,"\n",
    "1#",LV_SYMBOL_LEFT," ",LV_SYMBOL_RIGHT,".",LV_SYMBOL_OK,""
};
static const char *const upper[] = {
    "Q","W","E","R","T","Z","U","I","O","P","Ü","\n",
    "A","S","D","F","G","H","J","K","L","Ö","Ä","\n",
    "abc","Y","X","C","V","B","N","M","ß",LV_SYMBOL_BACKSPACE,"\n",
    "1#",LV_SYMBOL_LEFT," ",LV_SYMBOL_RIGHT,".",LV_SYMBOL_OK,""
};
static const lv_buttonmatrix_ctrl_t key_weights[] = {
    1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,
    2,1,1,1,1,1,1,1,1,2,
    2,2,5,2,1,2
};

void gallery_caption_open(const char *text, int limit, const void *font, size_t font_size)
{
    if (!display) {
        lv_init();
        lv_tick_set_cb(milliseconds);
        display = lv_display_create(WIDTH, HEIGHT);
        lv_display_set_color_format(display, LV_COLOR_FORMAT_RGB565);
        lv_display_set_buffers(display, draw_buffer, NULL, sizeof(draw_buffer), LV_DISPLAY_RENDER_MODE_PARTIAL);
        lv_display_set_flush_cb(display, flush);
        text_font = lv_tiny_ttf_create_data(font, font_size, 35);
        if (text_font) text_font->fallback = &lv_font_montserrat_32;
        lv_display_set_theme(display, lv_theme_default_init(display, lv_color_hex(0x4cc9f0),
            lv_color_hex(0x16718c), true, text_font ? text_font : &lv_font_montserrat_32));
        touch = lv_indev_create();
        lv_indev_set_type(touch, LV_INDEV_TYPE_POINTER);
        lv_indev_set_read_cb(touch, read_touch);
        lv_indev_set_mode(touch, LV_INDEV_MODE_EVENT);

        screen = lv_screen_active();
        lv_obj_remove_flag(screen, LV_OBJ_FLAG_SCROLLABLE);
        lv_obj_set_style_bg_color(screen, lv_color_black(), 0);

        lv_obj_t *title = lv_label_create(screen);
        lv_label_set_text(title, "Optional caption");
        lv_obj_set_pos(title, 24, 76);

        field = lv_textarea_create(screen);
        lv_obj_set_pos(field, 24, 150);
        lv_obj_set_size(field, WIDTH - 48, 350);
        lv_textarea_set_cursor_click_pos(field, true);
        lv_obj_set_style_pad_all(field, 20, 0);
        lv_obj_set_style_bg_color(field, lv_color_hex(0x1c1e24), 0);
        lv_obj_set_style_bg_color(field, lv_color_hex(0x4cc9f0), LV_PART_CURSOR);
        lv_obj_set_style_bg_opa(field, LV_OPA_COVER, LV_PART_CURSOR);

        counter = lv_label_create(screen);
        lv_obj_set_pos(counter, 27, 530);
        lv_obj_add_event_cb(field, update_counter, LV_EVENT_VALUE_CHANGED, NULL);

        lv_obj_t *button = lv_button_create(screen);
        lv_obj_set_size(button, 176, 84);
        lv_obj_set_pos(button, WIDTH - 200, 520);
        lv_obj_add_event_cb(button, finish, LV_EVENT_CLICKED, NULL);
        lv_obj_t *label = lv_label_create(button);
        lv_label_set_text(label, "Done");
        lv_obj_center(label);

        keyboard = lv_keyboard_create(screen);
        lv_obj_set_size(keyboard, WIDTH, 554);
        lv_obj_align(keyboard, LV_ALIGN_BOTTOM_MID, 0, -30);
        lv_keyboard_set_map(keyboard, LV_KEYBOARD_MODE_TEXT_LOWER, lower, key_weights);
        lv_keyboard_set_map(keyboard, LV_KEYBOARD_MODE_TEXT_UPPER, upper, key_weights);
        lv_keyboard_set_textarea(keyboard, field);
        lv_obj_add_event_cb(keyboard, finish, LV_EVENT_READY, NULL);
        lv_obj_add_event_cb(keyboard, finish, LV_EVENT_CANCEL, NULL);
        lv_obj_add_event_cb(keyboard, key_feedback, LV_EVENT_VALUE_CHANGED, NULL);
    }

    max_chars = limit;
    done = false;
    lv_indev_reset(touch, NULL);
    pointer.state = LV_INDEV_STATE_RELEASED;
    lv_keyboard_set_mode(keyboard, LV_KEYBOARD_MODE_TEXT_LOWER);
    lv_textarea_set_max_length(field, limit);
    lv_textarea_set_text(field, text);
    lv_textarea_set_cursor_pos(field, LV_TEXTAREA_CURSOR_LAST);
    lv_obj_add_state(field, LV_STATE_FOCUSED);
    update_counter(NULL);
    lv_obj_invalidate(screen);
}

bool gallery_caption_touch(int x, int y, bool pressed)
{
    pointer.point.x = x;
    pointer.point.y = y;
    pointer.state = pressed ? LV_INDEV_STATE_PRESSED : LV_INDEV_STATE_RELEASED;
    lv_indev_read(touch);
    return done;
}

void gallery_caption_draw(uint8_t *pixels)
{
    canvas = pixels;
    if (pointer.state == LV_INDEV_STATE_PRESSED) lv_indev_read(touch);
    lv_timer_handler();
    lv_refr_now(display);
    canvas = NULL;
}

const char *gallery_caption_text(void)
{
    return lv_textarea_get_text(field);
}
