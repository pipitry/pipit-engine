// SPDX-License-Identifier: MIT OR Apache-2.0
#include <SDL3/SDL_init.h>

const char *pipit_error(void)
{
    return SDL_GetError();
}

#ifdef SDL_PLATFORM_ANDROID
bool pipit_android_without_events(void)
{
    // Both video and audio imply events, including references held by the host.
    return SDL_WasInit(SDL_INIT_EVENTS) == 0;
}
#endif

bool pipit_start(bool audio)
{
    return SDL_InitSubSystem(audio ? SDL_INIT_AUDIO : SDL_INIT_VIDEO);
}

void pipit_stop(bool audio)
{
    SDL_QuitSubSystem(audio ? SDL_INIT_AUDIO : SDL_INIT_VIDEO);
}

#ifdef PIPIT_AUDIO
#include <SDL3/SDL_audio.h>

SDL_AudioStream *pipit_open_audio(int rate)
{
    const SDL_AudioSpec spec = { SDL_AUDIO_F32, 2, rate };
    return SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &spec, NULL, NULL);
}
#endif
