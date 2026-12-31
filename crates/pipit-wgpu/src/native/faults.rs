use super::*;
use std::sync::atomic::Ordering;
#[test]
fn scoped_validation_returns_errors_and_device_loss_is_terminal() {
    let gpu = Native::open(AdapterPolicy::HighPerformance).unwrap();
    let result = gpu.scoped("invalid creation", || {
        gpu.device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: 16,
            usage: w::BufferUsages::MAP_READ | w::BufferUsages::VERTEX,
            mapped_at_creation: false,
        })
    });
    assert!(matches!(
        result,
        Err(Error::Driver {
            operation: "invalid creation",
            ..
        })
    ));
    assert!(gpu.check().is_ok());
    gpu.uncaptured.store(true, Ordering::Release);
    assert!(matches!(gpu.check(), Err(Error::RecoveryRequired)));
    gpu.recover().unwrap();
    assert!(gpu.check().is_ok());
    gpu.lost.store(true, Ordering::Release);
    assert!(matches!(gpu.recover(), Err(Error::Graphics(_))));
    assert!(gpu.check().is_err());
}
