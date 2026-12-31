//! Run via python3 scripts/surface-smoke.py on a machine with a native display.
use pipit_sdl::window::{Window, WindowHost};
use pipit_wgpu::*;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

fn image(d: &mut GraphicsDevice) -> Result<GpuTextureId, Error> {
    d.gpu_texture(TextureDesc {
        size: [37, 29],
        usage: TextureUsage::Color,
        format: TextureFormat::Rgba8Unorm,
        samples: SampleCount::One,
    })
}

fn scene(
    d: &mut GraphicsDevice,
    t: &mut WgpuTarget<'_>,
    img: GpuTextureId,
) -> Result<Result<bool, Error>, Error> {
    d.frame_and_present(t, img, |f| {
        f.attachment_pass(RenderTargets::new(img, LoadOp::Clear([1., 0., 0., 1.])))
    })
}

fn hidden(w: &mut Window) -> Result<(), Error> {
    let mut lease = w.native_surface()?;
    let host = lease.host();
    let fail = Cell::new(false);
    let calls = Cell::new(0);
    let size = |h: &WindowHost<'_>| {
        calls.set(calls.get() + 1);
        if fail.get() {
            Err(Error::Graphics("injected size error"))
        } else {
            h.drawable_size()
        }
    };
    GraphicsDevice::with_surface(Default::default(), &host, size, |d, t| {
        let img = image(d)?;
        assert!(d.present_texture(t, img).is_err());
        assert_eq!(d.present_frame(t, None)?, PresentOutcome::Idle);
        assert_eq!(calls.get(), 0);
        let result = d.frame_and_present(t, img, |f| {
            f.attachment_pass(RenderTargets::new(img, LoadOp::Clear([0.; 4])))?;
            Err(Error::Graphics("abort scene"))
        });
        assert_eq!(result, Err(Error::Graphics("abort scene")));
        assert_eq!(calls.get(), 0);
        assert_eq!(d.stats().submitted, 0);
        assert!(!scene(d, t, img)??);
        assert_eq!(
            d.present_texture(t, img)?,
            PresentOutcome::SwapchainUnavailable
        );
        assert_eq!(d.stats().submitted, 1);
        fail.set(true);
        let rb = d.reserve_readback(4)?;
        let result = d.frame_and_present(t, img, |f| {
            f.attachment_pass(RenderTargets::new(img, LoadOp::Clear([0., 1., 0., 1.])))?;
            f.download_region(img, Rect::full([1, 1]), rb)
        })?;
        assert_eq!(result, Err(Error::Graphics("injected size error")));
        assert_eq!(d.stats().submitted, 2);
        let mut pixel = [0; 4];
        d.map_readback_wait(rb, &mut pixel)?;
        assert_eq!(pixel, [0, 255, 0, 255]);
        d.release_readback(rb)?;
        t.host().set_title("hidden probe")?;
        assert_eq!(t.host().title(), "hidden probe");
        t.host().set_ime(false)?;
        t.host().set_cursor_visible(t.host().cursor_visible())?;
        let _ = t.host().wait(Duration::ZERO)?;
        println!(
            "{} {}: hidden unavailable, clean idle, aborted scene, injected failure capture={pixel:?}",
            d.driver(),
            d.adapter_info().name
        );
        Ok(())
    })
}

fn present(w: &mut Window) -> Result<(), Error> {
    let mut lease = w.native_surface()?;
    let host = lease.host();
    // Metal permits drawing to an unmapped layer. Opt into it only in this
    // test, independently of the production hidden-window throttle above.
    let pixels = |h: &WindowHost<'_>| {
        if cfg!(target_os = "macos") {
            Ok(h.metrics()?.pixels.map(|p| p.max(0) as u32))
        } else {
            h.drawable_size()
        }
    };
    GraphicsDevice::with_surface(Default::default(), &host, pixels, |d, t| {
        if cfg!(target_os = "macos") {
            assert_eq!(d.driver(), "metal");
        }
        let img = image(d)?;
        assert!(scene(d, t, img)??);
        assert_eq!(d.stats().submitted, 1);
        let before = t.host().metrics()?;
        t.host().set_logical_size([173, 111])?;
        for _ in 0..40 {
            while t.host().poll()?.is_some() {}
            if t.host().metrics()?.logical == [173, 111] {
                break;
            }
            let _ = t.host().wait(Duration::from_millis(10))?;
        }
        let after = t.host().metrics()?;
        assert_ne!(before.logical, after.logical);
        assert_ne!(before.pixels, after.pixels);
        assert_eq!(d.present_texture(t, img)?, PresentOutcome::Presented);
        assert_eq!(d.present_frame(t, None)?, PresentOutcome::Idle);
        assert_eq!(d.stats().submitted, 2);
        assert_eq!(d.completed(true)?, 2);
        println!(
            "{} scene + present_texture: {before:?} -> {after:?}, 2 submissions",
            d.driver()
        );
        Ok(())
    })
}

fn unwind(w: &mut Window) -> Result<(), Error> {
    let lease = w.native_surface()?;
    let epoch = lease.epoch();
    let result = GraphicsDevice::with_surface(
        Default::default(),
        &lease,
        |s| s.drawable_size(),
        |_, _| Err::<(), _>(Error::Graphics("callback")),
    );
    assert_eq!(result, Err(Error::Graphics("callback")));
    drop(lease);
    let panic = catch_unwind(AssertUnwindSafe(|| -> Result<(), Error> {
        let lease = w.native_surface()?;
        assert!(lease.epoch() > epoch);
        GraphicsDevice::with_surface(
            Default::default(),
            &lease,
            |s| s.drawable_size(),
            |d, t| {
                let img = image(d)?;
                d.frame_and_present(t, img, |_| panic!("intentional unwind"))??;
                Ok(())
            },
        )
    }));
    assert_eq!(
        panic.unwrap_err().downcast_ref::<&str>(),
        Some(&"intentional unwind")
    );
    let lease = w.native_surface()?;
    assert!(lease.epoch() > epoch + 1);
    println!(
        "callback error + panic recovered; fresh epoch={}",
        lease.epoch()
    );
    Ok(())
}

fn main() -> Result<(), Error> {
    assert_eq!(std::env::var("SDL_AUDIO_DRIVER").as_deref(), Ok("dummy"));
    if std::env::var("SDL_VIDEO_DRIVER").as_deref() == Ok("dummy") {
        let mut w = Window::new("dummy", [100, 80], true)?;
        assert!(w.native_surface().is_err());
        println!("dummy rejected");
        return Ok(());
    }
    let mut w = Window::new("hidden", [100, 80], true)?;
    hidden(&mut w)?;
    unwind(&mut w)?;
    drop(w);
    for _ in 0..3 {
        let mut w = Window::new("surface", [100, 80], cfg!(target_os = "macos"))?;
        present(&mut w)?;
    }
    Ok(())
}
