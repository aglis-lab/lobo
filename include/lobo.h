/* Lobo Embeddable Engine C ABI — matches src/ffi.rs */
#ifndef LOBO_H
#define LOBO_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LoboEngineHandle LoboEngineHandle;

typedef void (*LoboWakeCallback)(void *user_data);

enum {
  LOBO_TOUCH_DOWN = 0,
  LOBO_TOUCH_MOVE = 1,
  LOBO_TOUCH_UP = 2,
  LOBO_TOUCH_CANCEL = 3,
};

enum {
  LOBO_INPUT_TEXT = 0,
  LOBO_INPUT_MULTILINE = 1,
  LOBO_INPUT_NUMBER = 2,
  LOBO_INPUT_EMAIL = 3,
  LOBO_INPUT_PASSWORD = 4,
  LOBO_INPUT_PHONE = 5,
  LOBO_INPUT_URL = 6,
};

enum {
  LOBO_MOD_CTRL = 1 << 0,
  LOBO_MOD_ALT = 1 << 1,
  LOBO_MOD_SHIFT = 1 << 2,
  LOBO_MOD_META = 1 << 3,
};

typedef struct LoboTickInfo {
  bool has_frame;
  bool request_next_frame;
  bool exit_requested;
  bool ime_enabled;
  uint32_t ime_input_type;
  float ime_x;
  float ime_y;
  float ime_width;
  float ime_height;
  uint32_t cursor_icon;
  uint32_t pixel_width;
  uint32_t pixel_height;
} LoboTickInfo;

LoboEngineHandle *lobo_engine_create(
  float width,
  float height,
  float scale,
  LoboWakeCallback wake_cb,
  void *user_data
);

void lobo_engine_destroy(LoboEngineHandle *handle);

void lobo_engine_resize(LoboEngineHandle *handle, float width, float height, float scale);

void lobo_engine_set_safe_area(
  LoboEngineHandle *handle,
  float left,
  float top,
  float right,
  float bottom
);

void lobo_engine_set_view_insets(
  LoboEngineHandle *handle,
  float left,
  float top,
  float right,
  float bottom
);

void lobo_engine_set_dark_mode(LoboEngineHandle *handle, bool dark);
void lobo_engine_suspend(LoboEngineHandle *handle);
void lobo_engine_resume(LoboEngineHandle *handle);

bool lobo_engine_touch(
  LoboEngineHandle *handle,
  uint32_t phase,
  uint64_t pointer_id,
  float x,
  float y
);

bool lobo_engine_key(LoboEngineHandle *handle, uint32_t codepoint, uint32_t modifiers);
bool lobo_engine_ime_preedit(LoboEngineHandle *handle, const uint8_t *utf8_ptr, size_t len);
bool lobo_engine_ime_commit(LoboEngineHandle *handle, const uint8_t *utf8_ptr, size_t len);
bool lobo_engine_back(LoboEngineHandle *handle);

void lobo_engine_set_clipboard(const uint8_t *utf8_ptr, size_t len);
size_t lobo_engine_get_clipboard(uint8_t *out_buf, size_t cap);

bool lobo_engine_tick(LoboEngineHandle *handle, LoboTickInfo *out_tick);
const uint8_t *lobo_engine_pixels(
  const LoboEngineHandle *handle,
  uint32_t *out_width,
  uint32_t *out_height
);

size_t lobo_engine_accessibility_json(
  const LoboEngineHandle *handle,
  uint8_t *out_buf,
  size_t cap
);

bool lobo_engine_accessibility_action(
  LoboEngineHandle *handle,
  uint64_t node_id,
  uint32_t action_kind,
  const uint8_t *arg_utf8,
  size_t arg_len
);

#ifdef __cplusplus
}
#endif

#endif /* LOBO_H */
