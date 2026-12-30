//! Exercise both video release orders and a second logical audio device.
use pipit_sdl::{Error, audio::Pump, window::Window};

const AUDIO: u32 = 0x10;
const VIDEO: u32 = 0x20;
unsafe extern "C" {
    fn SDL_WasInit(flags: u32) -> u32;
    fn SDL_InitSubSystem(flags: u32) -> bool;
    fn SDL_QuitSubSystem(flags: u32);
}

fn expect(flags: u32) {
    // SAFETY: called on the main thread. Ignore unrelated implied subsystems.
    let actual = unsafe { SDL_WasInit(VIDEO | AUDIO) };
    assert_eq!(actual, flags);
    println!(
        "SDL video={} audio={}",
        flags & VIDEO != 0,
        flags & AUDIO != 0
    );
}

pub fn with_gpu() -> Result<Window, Error> {
    expect(VIDEO);
    let hidden = || Window::new("Pipit coexistence", [64, 64], true);
    let first = hidden()?;
    let audio = Pump::open()?;
    let second = Pump::open()?;
    expect(VIDEO | AUDIO);
    drop(first);
    drop(second);
    expect(VIDEO | AUDIO);
    assert_eq!(audio.queued_frames()?, 0);
    let retained = hidden()?;
    drop(audio);
    expect(VIDEO);
    Ok(retained)
}

pub fn after_gpu(window: Window) -> Result<(), Error> {
    expect(VIDEO);
    assert_eq!(window.metrics()?.logical, [64, 64]);
    drop(window);
    expect(0);
    // SAFETY: host takes and later balances its own reference on this thread.
    assert!(unsafe { SDL_InitSubSystem(AUDIO) });
    drop(Pump::open()?);
    expect(AUDIO);
    unsafe { SDL_QuitSubSystem(AUDIO) };
    expect(0);
    Ok(())
}
