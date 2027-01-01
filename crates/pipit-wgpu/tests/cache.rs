use pipit_wgpu::*;
use pshd::{Kind, Stage};
mod support;
use support::*;
#[test]
fn bounded_caches_and_flight_reuse() -> Result {
    let abi = layout(
        Stage::Compute,
        [1; 3],
        &[(Kind::ReadBuffer, 0, 4), (Kind::WriteBuffer, 0, 4)],
    );
    let code = fixture!("copyValue", "copyValue", &abi);
    let k = ComputeKernel::parse(&code, "copyValue", &abi)?;
    let mut d = GraphicsDevice::new(DeviceConfig {
        transfer: TransferLimits {
            baseline: 1024,
            max_bytes: 4096,
        },
        ..config(ShaderPolicy::ForceWgsl)
    })?;
    let p = d.compute_pipeline(&k, &[])?;
    let other = d.compute_pipeline(&k, &[])?;
    assert_eq!(d.metrics().pipeline_hits, 1);
    d.release_compute_pipeline(other)?;
    let a = d.gpu_buffer(BufferKind::Storage, 4)?;
    let b = d.gpu_buffer(BufferKind::Storage, 4)?;
    let dispatch = ComputeDispatch {
        groups: [1; 3],
        bindings: &[
            bind(0, Resource::ReadBuffer(a.range())),
            bind(0, Resource::WriteBuffer(b.range())),
        ],
    };
    for i in 0..8u32 {
        let _ = d.frame(|f| {
            f.write_buffer(a, 0, &i.to_ne_bytes())?;
            f.dispatch(p, &dispatch)
        })?;
    }
    d.completed(true)?;
    assert!(d.metrics().bind_group_hits >= 6);
    assert!(d.stats().allocated_sets <= 2);
    assert!(d.stats().reused_sets >= 6);
    let mut value = [0; 4];
    d.read_buffer(b.range(), &mut value)?;
    assert_eq!(u32::from_ne_bytes(value), 7);
    d.release_buffer(a)?;
    let a2 = d.gpu_buffer(BufferKind::Storage, 4)?;
    assert_ne!(a2, a);
    assert!(d.frame(|f| f.dispatch(p, &dispatch)).is_err());
    let big = d.gpu_buffer(BufferKind::Vertex, 2048)?;
    for _ in 0..4 {
        let _ = d.frame(|f| f.write_buffer(big, 0, &[1; 2048]))?;
    }
    d.completed(true)?;
    assert!(d.stats().transient_sets >= 4);
    assert_eq!(d.stats().transient_sets, d.stats().released_transient_sets);
    let before = d.stats().submitted;
    let cancelled = d.reserve_readback(2048)?;
    assert!(
        d.frame(|f| {
            f.write_buffer(big, 0, &[2; 2048])?;
            f.download_buffer(big.range(), cancelled)?;
            f.write_buffer(big, 0, &[3; 2048])?;
            f.write_buffer(big, 0, &[4; 2048])
        })
        .is_err()
    );
    assert_eq!(d.stats().submitted, before);
    d.release_readback(cancelled)?;
    let mut result = [0; 2048];
    d.read_buffer(big.range(), &mut result)?;
    assert_eq!(result, [1; 2048]);
    Ok(())
}
