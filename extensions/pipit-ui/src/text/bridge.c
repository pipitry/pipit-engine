#include <SDL3_ttf/SDL_ttf.h>

#if SDL_TTF_VERSION != SDL_VERSIONNUM(3, 2, 2)
#error "pipit-ui/ttf requires SDL3_ttf 3.2.2 headers"
#endif

bool pipit_ttf_init(void) {
    if (!TTF_Init()) return false;
    if (TTF_Version() == SDL_TTF_VERSION) return true;
    TTF_Quit();
    return SDL_SetError("expected SDL3_ttf 3.2.2 at runtime");
}

void pipit_ttf_quit(void) { TTF_Quit(); }
void pipit_ttf_cleanup_thread(void) { SDL_CleanupTLS(); }
int pipit_ttf_count(void) { return TTF_WasInit(); }
int pipit_ttf_version(void) { return TTF_Version(); }
const char *pipit_ttf_error(void) { return SDL_GetError(); }

// Explicit stream ownership also covers font-open failures. The Rust owner
// keeps the memory stable until both native handles have been released.
void *pipit_ttf_open(const void *data, size_t len, float size, void **stream) {
    SDL_IOStream *io = SDL_IOFromConstMem(data, len);
    if (!io) return NULL;
    TTF_Font *font = TTF_OpenFontIO(io, false, size);
    if (!font) {
        SDL_CloseIO(io);
        return NULL;
    }
    *stream = io;
    return font;
}

void pipit_ttf_close(void *font, void *stream) {
    TTF_CloseFont(font);
    SDL_CloseIO(stream);
}

bool pipit_ttf_measure(void *font, const char *text, size_t len, int wrap,
                       int *w, int *h, int *baseline) {
    *baseline = TTF_GetFontAscent(font);
    return TTF_GetStringSizeWrapped(font, text, len, wrap, w, h);
}

bool pipit_ttf_has(void *font, Uint32 ch) { return TTF_FontHasGlyph(font, ch); }

bool pipit_ttf_advance(void *font, Uint32 ch, int *advance) {
    return TTF_GetGlyphMetrics(font, ch, NULL, NULL, NULL, NULL, advance);
}

// A tight image is positioned from the pen and baseline, not stretched to
// the advance. Keep the line-box surface for fixed-resolution callers.
void *pipit_ttf_render(void *font, Uint32 ch, int *w, int *h, int *bearing) {
    SDL_Surface *s;
    if (bearing) {
        if (!TTF_GetGlyphMetrics(font, ch, &bearing[0], NULL, NULL, &bearing[1], NULL)) return NULL;
        s = TTF_GetGlyphImage(font, ch, NULL);
    } else {
        const SDL_Color white = {255, 255, 255, 255};
        s = TTF_RenderGlyph_Blended(font, ch, white);
    }
    if (!s) return NULL;
    *w = s->w;
    *h = s->h;
    return s;
}

bool pipit_ttf_copy(void *surface, Uint8 *out, size_t capacity) {
    SDL_Surface *s = surface;
    if (s->format != SDL_PIXELFORMAT_ARGB8888 || s->w <= 0 || s->h <= 0 ||
        s->pitch / 4 < s->w || (size_t)s->w > capacity / (size_t)s->h) {
        return SDL_SetError("unexpected glyph surface or R8 size");
    }
    if (!SDL_LockSurface(s)) return false;
    for (int y = 0; y < s->h; ++y) {
        const Uint8 *row = (const Uint8 *)s->pixels + (size_t)y * s->pitch;
        for (int x = 0; x < s->w; ++x) {
            Uint32 argb;
            SDL_memcpy(&argb, row + 4 * x, sizeof(argb));
            *out++ = (Uint8)(argb >> 24);
        }
    }
    SDL_UnlockSurface(s);
    return true;
}

void pipit_ttf_destroy(void *surface) { SDL_DestroySurface(surface); }

int pipit_ttf_kerning(void *font, Uint32 left, Uint32 right) {
    int value = 0;
    return TTF_GetGlyphKerning(font, left, right, &value) ? value : 0;
}

bool pipit_ttf_resize(void *font, float size, int *height, int *ascent) {
    if (!TTF_SetFontSize(font, size)) return false;
    *height = TTF_GetFontHeight(font);
    *ascent = TTF_GetFontAscent(font);
    return true;
}
