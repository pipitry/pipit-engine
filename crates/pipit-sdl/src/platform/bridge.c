// SPDX-License-Identifier: MIT OR Apache-2.0
#include <SDL3/SDL_iostream.h>

SDL_IOStream *pipit_io_open(const char *path)
{
    return SDL_IOFromFile(path, "rb");
}

Sint64 pipit_io_size(SDL_IOStream *stream)
{
    return SDL_GetIOSize(stream);
}

Sint64 pipit_io_seek(SDL_IOStream *stream, Sint64 offset, int origin)
{
    switch (origin) {
    case 0: return SDL_SeekIO(stream, offset, SDL_IO_SEEK_SET);
    case 1: return SDL_SeekIO(stream, offset, SDL_IO_SEEK_CUR);
    case 2: return SDL_SeekIO(stream, offset, SDL_IO_SEEK_END);
    default: return -1;
    }
}

// Keep SDL's enum ABI here. A short read can deliver bytes AND an error.
int pipit_io_read(SDL_IOStream *stream, void *dst, size_t size, size_t *count)
{
    *count = SDL_ReadIO(stream, dst, size);
    switch (SDL_GetIOStatus(stream)) {
    case SDL_IO_STATUS_READY: return *count ? 1 : -1;
    case SDL_IO_STATUS_EOF: return 0;
    case SDL_IO_STATUS_NOT_READY: return -2;
    case SDL_IO_STATUS_ERROR:
    default: return -1;
    }
}

void pipit_io_close(SDL_IOStream *stream)
{
    SDL_CloseIO(stream);
}

#ifdef SDL_PLATFORM_ANDROID
#include <SDL3/SDL_system.h>

const char *pipit_android_internal_storage_path(void)
{
    return SDL_GetAndroidInternalStoragePath();
}
#endif
