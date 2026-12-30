// SPDX-License-Identifier: MIT OR Apache-2.0
#include <stddef.h>
#include <SDL3/SDL_events.h>
#include <SDL3/SDL_hints.h>
#include <SDL3/SDL_touch.h>

SDL_COMPILE_TIME_ASSERT(touch_mouse_id, SDL_TOUCH_MOUSEID == SDL_MAX_UINT32);
SDL_COMPILE_TIME_ASSERT(mouse_id_width, sizeof(SDL_MouseID) == 4);
SDL_COMPILE_TIME_ASSERT(event_size, sizeof(SDL_Event) == 128);

// SDL can send pressure warnings on a platform thread, even without a
// queued poll event. Never call the renderer, allocate or block here.
static SDL_AtomicInt pressure;

static bool SDLCALL watch_pressure(void *unused, SDL_Event *event)
{
    (void)unused;
    if (event->type == SDL_EVENT_LOW_MEMORY) {
        SDL_SetAtomicInt(&pressure, 1);
    }
    return true;
}

bool pipit_watch_pressure(bool enable)
{
    if (enable) {
        SDL_SetAtomicInt(&pressure, 0);
        return SDL_AddEventWatch(watch_pressure, NULL);
    }
    SDL_RemoveEventWatch(watch_pressure, NULL);
    return true;
}

bool pipit_take_pressure(void)
{
    return SDL_SetAtomicInt(&pressure, 0) != 0;
}

bool pipit_event_abi(const size_t *values, size_t count)
{
    const size_t expected[] = {
        SDL_EVENT_QUIT, SDL_EVENT_TERMINATING, SDL_EVENT_WILL_ENTER_BACKGROUND,
        SDL_EVENT_DID_ENTER_BACKGROUND, SDL_EVENT_DID_ENTER_FOREGROUND,
        SDL_EVENT_WINDOW_SHOWN, SDL_EVENT_WINDOW_HIDDEN, SDL_EVENT_WINDOW_EXPOSED,
        SDL_EVENT_WINDOW_RESIZED, SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED,
        SDL_EVENT_WINDOW_MINIMIZED, SDL_EVENT_WINDOW_MAXIMIZED, SDL_EVENT_WINDOW_RESTORED,
        SDL_EVENT_WINDOW_FOCUS_GAINED, SDL_EVENT_WINDOW_FOCUS_LOST, SDL_EVENT_WINDOW_CLOSE_REQUESTED,
        SDL_EVENT_WINDOW_DISPLAY_CHANGED, SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED, SDL_EVENT_WINDOW_SAFE_AREA_CHANGED, SDL_EVENT_WINDOW_OCCLUDED,
        SDL_EVENT_KEY_DOWN, SDL_EVENT_KEY_UP, SDL_EVENT_TEXT_EDITING, SDL_EVENT_TEXT_INPUT,
        SDL_EVENT_MOUSE_MOTION, SDL_EVENT_MOUSE_BUTTON_DOWN, SDL_EVENT_MOUSE_BUTTON_UP, SDL_EVENT_MOUSE_WHEEL,
        SDL_EVENT_FINGER_DOWN, SDL_EVENT_FINGER_UP, SDL_EVENT_FINGER_MOTION, SDL_EVENT_FINGER_CANCELED,
        SDL_MOUSEWHEEL_FLIPPED, SDL_TOUCH_MOUSEID,
        sizeof(SDL_Event), _Alignof(SDL_Event), sizeof(SDL_CommonEvent),
        offsetof(SDL_WindowEvent, windowID), offsetof(SDL_WindowEvent, data1),
        offsetof(SDL_KeyboardEvent, windowID), offsetof(SDL_KeyboardEvent, which),
        offsetof(SDL_KeyboardEvent, scancode), offsetof(SDL_KeyboardEvent, key),
        offsetof(SDL_KeyboardEvent, mod), offsetof(SDL_KeyboardEvent, repeat),
        offsetof(SDL_TextInputEvent, windowID), offsetof(SDL_TextInputEvent, text),
        offsetof(SDL_TextEditingEvent, windowID), offsetof(SDL_TextEditingEvent, text),
        offsetof(SDL_TextEditingEvent, start), offsetof(SDL_TextEditingEvent, length),
        sizeof(SDL_MouseMotionEvent), offsetof(SDL_MouseMotionEvent, windowID), offsetof(SDL_MouseMotionEvent, which),
        offsetof(SDL_MouseMotionEvent, x), offsetof(SDL_MouseMotionEvent, xrel),
        sizeof(SDL_MouseButtonEvent), offsetof(SDL_MouseButtonEvent, windowID),
        offsetof(SDL_MouseButtonEvent, which), offsetof(SDL_MouseButtonEvent, button),
        offsetof(SDL_MouseButtonEvent, clicks), offsetof(SDL_MouseButtonEvent, x),
        sizeof(SDL_MouseWheelEvent), offsetof(SDL_MouseWheelEvent, windowID),
        offsetof(SDL_MouseWheelEvent, which), offsetof(SDL_MouseWheelEvent, x),
        offsetof(SDL_MouseWheelEvent, direction), offsetof(SDL_MouseWheelEvent, mouse_x), offsetof(SDL_MouseWheelEvent, integer_x),
        sizeof(SDL_TouchFingerEvent), offsetof(SDL_TouchFingerEvent, touchID), offsetof(SDL_TouchFingerEvent, fingerID),
        offsetof(SDL_TouchFingerEvent, x), offsetof(SDL_TouchFingerEvent, dx), offsetof(SDL_TouchFingerEvent, pressure),
        offsetof(SDL_TouchFingerEvent, windowID)
    };
    return count == SDL_arraysize(expected) && SDL_memcmp(expected, values, sizeof(expected)) == 0;
}

bool pipit_window_hints(bool landscape, bool trap_back)
{
    return (!landscape || SDL_SetHint(SDL_HINT_ORIENTATIONS, "LandscapeLeft LandscapeRight")) &&
           (!trap_back || SDL_SetHint(SDL_HINT_ANDROID_TRAP_BACK_BUTTON, "1"));
}

bool pipit_window_safe_area(SDL_Window *window, int rect[4])
{
    SDL_Rect area;
    if (!SDL_GetWindowSafeArea(window, &area)) return false;
    rect[0] = area.x;
    rect[1] = area.y;
    rect[2] = area.w;
    rect[3] = area.h;
    return true;
}

SDL_Window *pipit_window(const char *title, int width, int height, bool hidden, bool fullscreen)
{
    SDL_WindowFlags flags = SDL_WINDOW_HIGH_PIXEL_DENSITY |
                            (fullscreen ? SDL_WINDOW_FULLSCREEN : SDL_WINDOW_RESIZABLE);
    if (hidden) flags |= SDL_WINDOW_HIDDEN;
    return SDL_CreateWindow(title, width, height, flags);
}

bool pipit_set_window_size(SDL_Window *window, int width, int height)
{
    return SDL_SetWindowSize(window, width, height);
}
