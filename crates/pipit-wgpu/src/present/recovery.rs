use super::*;
use w::CurrentSurfaceTexture as Current;

#[derive(Debug, PartialEq)]
pub(super) enum Action<T> {
    Draw(T, bool),
    Skip,
    Reconfigure,
    Recreate,
}

pub(super) fn classify(status: Current) -> Result<Action<w::SurfaceTexture>, Error> {
    Ok(match status {
        Current::Success(d) => Action::Draw(d, false),
        Current::Suboptimal(d) => Action::Draw(d, true),
        Current::Timeout | Current::Occluded => Action::Skip,
        Current::Outdated => Action::Reconfigure,
        Current::Lost => Action::Recreate,
        Current::Validation => return Err(driver("acquire drawable", "surface validation failed")),
    })
}

/// Only publish a successfully configured surface. An empty capabilities
/// list or a scoped configure error drops the old object before the next
/// presentation can ask the lease for one replacement. No drawable is live.
pub(super) fn configure<T>(
    slot: &mut Option<T>,
    create: impl FnOnce() -> Result<T, Error>,
    apply: impl FnOnce(&T) -> Result<(), Error>,
) -> Result<(), Error> {
    let surface = match slot.take() {
        Some(surface) => surface,
        None => create()?,
    };
    apply(&surface)?;
    *slot = Some(surface);
    Ok(())
}

#[test]
fn configuration_failure_drops_old_surface_before_bounded_rebuild() {
    for error in [
        Error::Graphics("empty formats"),
        driver("configure surface", "InvalidSurface"),
    ] {
        let old = Rc::new(1);
        let weak = Rc::downgrade(&old);
        let mut surface = Some(old);
        assert!(configure(&mut surface, || unreachable!(), |_| Err(error)).is_err());
        assert!(surface.is_none());
        assert!(weak.upgrade().is_none());
        let mut creates = 0;
        for _ in 0..2 {
            configure(
                &mut surface,
                || {
                    creates += 1;
                    Ok(Rc::new(2))
                },
                |_| Ok(()),
            )
            .unwrap();
        }
        assert_eq!(creates, 1);
        assert_eq!(surface.as_deref(), Some(&2));
    }
}

/// Outdated is the only immediate retry, and every retry must resample
/// visibility and size. Never reconfigure with a live drawable.
pub(super) fn acquire<T>(
    mut attempt: impl FnMut() -> Result<Action<T>, Error>,
) -> Result<Option<T>, Error> {
    for _ in 0..2 {
        match attempt()? {
            Action::Draw(value, _) => return Ok(Some(value)),
            Action::Reconfigure => continue,
            Action::Skip | Action::Recreate => break,
        }
    }
    Ok(None)
}

#[test]
fn only_outdated_retries_and_never_more_than_once() {
    for (status, expected) in [
        (Current::Timeout, 1),
        (Current::Occluded, 1),
        (Current::Lost, 1),
        (Current::Outdated, 2),
    ] {
        let action = classify(status).unwrap();
        let mut calls = 0;
        let result = acquire(|| {
            calls += 1;
            Ok(match action {
                Action::Reconfigure => Action::Reconfigure,
                Action::Recreate => Action::Recreate,
                _ => Action::<()>::Skip,
            })
        });
        assert_eq!(result, Ok(None));
        assert_eq!(calls, expected);
    }
    assert!(matches!(
        classify(Current::Validation),
        Err(Error::Driver { .. })
    ));
    let mut calls = 0;
    assert_eq!(
        acquire(|| {
            calls += 1;
            Ok(if calls == 1 {
                Action::Reconfigure
            } else {
                Action::Draw(42, true)
            })
        }),
        Ok(Some(42))
    );
}
