#include <SDL3/SDL_video.h>
#include <SDL3/SDL_metal.h>
#ifdef SDL_PLATFORM_ANDROID
#include <android/native_window.h>
#include <stdint.h>
#include <SDL3/SDL_version.h>
#if !SDL_VERSION_ATLEAST(3, 4, 22)
#error "Android native window leases require SDL headers >= 3.4.22"
#endif
#endif

// No SDL GPU dependencies. Apple returns the view itself, never its layer.
typedef struct {
    void *view, *display;
    Sint64 screen, xid;
} PipitHandles;

bool pipit_native_visible(SDL_Window *window)
{
    return !(SDL_GetWindowFlags(window) & (SDL_WINDOW_HIDDEN | SDL_WINDOW_MINIMIZED | SDL_WINDOW_OCCLUDED));
}

bool pipit_native_handles(SDL_Window *window, PipitHandles *out)
{
    SDL_PropertiesID props = SDL_GetWindowProperties(window);
    if (!props) return false;
#if defined(SDL_PLATFORM_MACOS) || defined(SDL_PLATFORM_IOS)
    out->view = SDL_Metal_CreateView(window);
    return out->view != NULL;
#elif defined(SDL_PLATFORM_ANDROID)
    // Before upstream 7eaceaa1 the property could outlive SDL's reference.
    // Enforce the audited runtime floor here, even for direct bridge calls.
    if (SDL_GetVersion() < SDL_VERSIONNUM(3, 4, 22))
        return SDL_SetError("Android native window leases require SDL >= 3.4.22");
    // SDLActivity can clear the property and release its own reference on
    // another thread. Never wait for graphics or pump events under this lock.
    if (!SDL_LockProperties(props)) return false;
    ANativeWindow *win = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER, NULL);
    if (win) ANativeWindow_acquire(win);
    SDL_UnlockProperties(props);
    out->view = win;
    if (win) return true;
#elif defined(SDL_PLATFORM_WIN32)
    out->view = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_WIN32_HWND_POINTER, NULL);
    out->display = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_WIN32_INSTANCE_POINTER, NULL);
    if (out->view && out->display) return true;
#elif defined(SDL_PLATFORM_LINUX)
    out->display = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER, NULL);
    if (out->display) {
        out->view = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER, NULL);
        if (out->view) return true;
    } else {
        out->display = SDL_GetPointerProperty(props, SDL_PROP_WINDOW_X11_DISPLAY_POINTER, NULL);
        out->screen = SDL_GetNumberProperty(props, SDL_PROP_WINDOW_X11_SCREEN_NUMBER, -1);
        out->xid = SDL_GetNumberProperty(props, SDL_PROP_WINDOW_X11_WINDOW_NUMBER, 0);
        if (out->display && out->screen >= 0 && out->xid > 0) return true;
    }
#else
    (void)out;
#endif
    return SDL_SetError("No supported native window available for this video driver or lifecycle state");
}

#ifdef SDL_PLATFORM_ANDROID
// Identity snapshot only; never dereference or acquire after unlocking.
uintptr_t pipit_native_current(SDL_Window *window)
{
    SDL_PropertiesID props = SDL_GetWindowProperties(window);
    if (!props || !SDL_LockProperties(props)) return 0;
    uintptr_t current = (uintptr_t)SDL_GetPointerProperty(props, SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER, NULL);
    SDL_UnlockProperties(props);
    return current;
}
#endif

void pipit_native_release(void *view)
{
#if defined(SDL_PLATFORM_MACOS) || defined(SDL_PLATFORM_IOS)
    SDL_Metal_DestroyView(view);
#elif defined(SDL_PLATFORM_ANDROID)
    ANativeWindow_release(view);
#else
    (void)view;
#endif
}
