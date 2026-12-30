// Linked ONLY into the standalone scene probe (see README), never the renderer.
// Consume each command exactly once. Let Metal really execute the unfenced
// command or cancel it normally, then simulate a lost acknowledgement.
#include <SDL3/SDL.h>
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>

static bool selected(const char *name) {
    const char *mode = getenv("PIPIT_PROBE_FAULT");
    return mode && !strcmp(mode, name);
}

SDL_GPUFence *SDL_SubmitGPUCommandBufferAndAcquireFence(SDL_GPUCommandBuffer *cmd) {
    static unsigned submissions;
    // Warm up atlas, A, A + host buffer and B. Fail the next write only.
    if (++submissions == 5 && (selected("submit") || selected("host"))) {
        if (!SDL_SubmitGPUCommandBuffer(cmd)) abort();
        return NULL;
    }
    SDL_GPUFence *(*submit)(SDL_GPUCommandBuffer *) =
        dlsym(RTLD_NEXT, "SDL_SubmitGPUCommandBufferAndAcquireFence");
    if (!submit) abort();
    return submit(cmd);
}

bool SDL_CancelGPUCommandBuffer(SDL_GPUCommandBuffer *cmd) {
    bool (*cancel)(SDL_GPUCommandBuffer *) = dlsym(RTLD_NEXT, "SDL_CancelGPUCommandBuffer");
    if (!cancel || !cancel(cmd)) abort();
    static bool injected;
    if (!injected && (selected("cancel") || selected("patch"))) {
        injected = true;
        return false;
    }
    return true;
}
