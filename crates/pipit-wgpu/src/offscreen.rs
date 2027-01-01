use super::*;
use std::collections::VecDeque;

#[test]
fn failed_map_consumes_only_its_fifo_entry() -> support::Result {
    let abi = support::layout(
        Stage::Compute,
        [8, 1, 1],
        &[(Kind::ReadBuffer, 0, 16), (Kind::WriteBuffer, 0, 16)],
    );
    let code = support::fixture!("copy", "copyValues", &abi);
    let kernel = Kernel::parse(&code, "copyValues", &abi)?;
    let mut config = DeviceConfig {
        transfer: TransferLimits {
            baseline: 64,
            max_bytes: 64,
        },
        ..Default::default()
    };
    assert!(matches!(
        Offscreen::with_config(&kernel, 2, 8, config),
        Err(Error::InvalidLimits)
    ));
    config.transfer = TransferLimits {
        baseline: 512,
        max_bytes: 512,
    };
    config.staging.readback_bytes = 256;
    let mut fifo = Offscreen::with_config(&kernel, 2, 8, config)?;
    let _ = fifo.submit(&[[1.; 4]; 8])?;
    let _ = fifo.submit(&[[2.; 4]; 8])?;
    fifo.device.completed(true)?;
    let slot = fifo.queue[0].slot;
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Err(w::BufferAsyncError))?;
    fifo.device
        .resources
        .downloads
        .get(slot.key())?
        .borrow_mut()
        .state = readback::State::Mapping(rx);
    assert!(matches!(
        fifo.try_read(),
        Err(Error::Driver {
            operation: "map readback",
            ..
        })
    ));
    assert_eq!(fifo.stats().outstanding, 1);
    let _ = fifo.submit(&[[3.; 4]; 8])?;
    assert_eq!(fifo.wait_read()?, Some(vec![[2.; 4]; 8]));
    assert_eq!(fifo.wait_read()?, Some(vec![[3.; 4]; 8]));
    assert_eq!(fifo.device.resources.readback_usage.get(), 0);
    Ok(())
}

pub type Element = [f32; 4];
/// A two-storage-buffer float4 kernel for the bounded FIFO executor.
pub struct Kernel<'a>(ComputeKernel<'a>);
impl<'a> Kernel<'a> {
    pub fn parse(bytes: &'a [u8], entry: &str, expected: &Layout) -> Result<Self, Error> {
        let kernel = ComputeKernel::parse(bytes, entry, expected)?;
        let bindings = [Kind::ReadBuffer, Kind::WriteBuffer].map(|kind| pshd::Binding {
            kind,
            slot: 0,
            bytes: 16,
        });
        if !matches!(expected.workgroup(), [1..=128, 1, 1]) || expected.bindings() != bindings {
            return Err(Error::Shader("unsupported offscreen compute layout"));
        }
        Ok(Self(kernel))
    }
    pub fn select(&self, formats: &[Format]) -> Result<Payload<'a>, Error> {
        self.0.select(formats)
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub allocated_sets: usize,
    pub reused_sets: u64,
    pub submitted: u64,
    pub outstanding: usize,
    pub recovery_required: bool,
}
struct Set {
    src: GpuBufferId,
    dst: GpuBufferId,
}
struct Pending {
    slot: ReadbackId,
    set: Set,
    elements: usize,
}
/// FIFO slots remain occupied until their output has been consumed.
pub struct Offscreen {
    device: GraphicsDevice,
    pipeline: ComputePipelineId,
    pool: backend::TransferPool<Set>,
    queue: VecDeque<Pending>,
    capacity: usize,
    threads: usize,
    format: Format,
    quarantined: Vec<Set>,
}
impl Offscreen {
    pub fn new(kernel: &Kernel<'_>, frames: usize, capacity: usize) -> Result<Self, Error> {
        Self::with_config(kernel, frames, capacity, DeviceConfig::default())
    }
    pub fn with_config(
        kernel: &Kernel<'_>,
        frames: usize,
        capacity: usize,
        config: DeviceConfig,
    ) -> Result<Self, Error> {
        let threads = kernel.0.layout().workgroup()[0] as usize;
        if !(1..=8).contains(&frames)
            || !(1..=65536).contains(&capacity)
            || !capacity.is_multiple_of(threads)
            || capacity / threads > 65535
        {
            return Err(Error::InvalidLimits);
        }
        let bytes = (capacity as u32)
            .checked_mul(16)
            .ok_or(Error::InvalidLimits)?;
        let downloads = u64::from(bytes)
            .checked_mul(frames as u64)
            .ok_or(Error::InvalidLimits)?;
        if bytes > config.transfer.max_bytes || downloads > config.staging.readback_bytes {
            return Err(Error::InvalidLimits);
        }
        config.validate()?;
        upload::Plan::new(config).reserve(bytes.into())?;
        let mut device = GraphicsDevice::new(config)?;
        let pipeline = device.compute_pipeline(&kernel.0, &[])?;
        let format = device.compute_format(pipeline)?;
        Ok(Self {
            device,
            pipeline,
            pool: backend::TransferPool::new(frames),
            queue: VecDeque::new(),
            capacity,
            threads,
            format,
            quarantined: Vec::new(),
        })
    }
    pub fn driver(&self) -> &str {
        self.device.driver()
    }
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn stats(&self) -> Stats {
        Stats {
            allocated_sets: self.pool.allocated,
            reused_sets: self.pool.reused,
            submitted: self.device.stats().submitted,
            outstanding: self.queue.len(),
            recovery_required: self.device.stats().recovery_required,
        }
    }
    pub fn submit(&mut self, input: &[Element]) -> Result<Receipt, Error> {
        if input.is_empty() {
            return Ok(Receipt::Idle);
        }
        if input.len() > self.capacity || !input.len().is_multiple_of(self.threads) {
            return Err(Error::InvalidDispatch);
        }
        let bytes = self.capacity as u32 * 16;
        let device = &mut self.device;
        device.gpu.check()?;
        if device.stats().recovery_required {
            return Err(Error::RecoveryRequired);
        }
        let set = self.pool.checkout(|| {
            let src = device.gpu_buffer(BufferKind::Storage, bytes)?;
            match device.gpu_buffer(BufferKind::Storage, bytes) {
                Ok(dst) => Ok(Set { src, dst }),
                Err(e) => {
                    let _ = device.release_buffer(src);
                    Err(e)
                }
            }
        })?;
        let mut data = vec![0; bytes as usize];
        for (word, value) in data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(input.iter().flatten())
        {
            word.copy_from_slice(&value.to_ne_bytes());
        }
        let slot = match device.reserve_readback(input.len() as u32 * 16) {
            Ok(s) => s,
            Err(e) => {
                self.pool.recycle(set);
                return Err(e);
            }
        };
        let result = device.frame(|f| {
            f.write_buffer(set.src, 0, &data)?;
            f.dispatch(
                self.pipeline,
                &ComputeDispatch {
                    groups: [(input.len() / self.threads) as u32, 1, 1],
                    bindings: &[
                        ComputeBinding {
                            slot: 0,
                            resource: Resource::ReadBuffer(set.src.range()),
                        },
                        ComputeBinding {
                            slot: 0,
                            resource: Resource::WriteBuffer(set.dst.range()),
                        },
                    ],
                },
            )?;
            f.download_buffer(
                BufferRange {
                    bytes: input.len() as u32 * 16,
                    ..set.dst.range()
                },
                slot,
            )
        });
        match result {
            Ok(receipt) => {
                self.queue.push_back(Pending {
                    slot,
                    set,
                    elements: input.len(),
                });
                Ok(receipt)
            }
            Err(e) => {
                let _ = device.release_readback(slot);
                if device.stats().recovery_required {
                    self.quarantined.push(set);
                } else {
                    self.pool.recycle(set);
                }
                Err(e)
            }
        }
    }
    pub fn try_read(&mut self) -> Result<Option<Vec<Element>>, Error> {
        self.read(false)
    }
    pub fn wait_read(&mut self) -> Result<Option<Vec<Element>>, Error> {
        self.read(true)
    }
    fn read(&mut self, wait: bool) -> Result<Option<Vec<Element>>, Error> {
        let Some(front) = self.queue.front() else {
            return Ok(None);
        };
        let mut data = vec![0; front.elements * 16];
        let mapped = self.device.map(front.slot, &mut data, wait);
        match &mapped {
            Ok(false) => {
                return if wait {
                    Err(Error::Graphics("mapping did not complete"))
                } else {
                    Ok(None)
                };
            }
            Err(_)
                if !matches!(
                    self.device
                        .resources
                        .downloads
                        .get(front.slot.key())?
                        .borrow()
                        .state,
                    readback::State::Failed
                ) =>
            {
                return mapped.map(|_| None);
            }
            _ => {}
        }
        // A failed map callback is terminal for this result, not the FIFO.
        // Mapping only starts after completion, so the set is safe to reuse.
        self.device.release_readback(front.slot)?;
        let p = self
            .queue
            .pop_front()
            .ok_or(Error::Graphics("missing FIFO slot"))?;
        self.pool.recycle(p.set);
        mapped?;
        let result = data
            .as_chunks::<16>()
            .0
            .iter()
            .map(|v| {
                std::array::from_fn(|i| {
                    f32::from_ne_bytes([v[i * 4], v[i * 4 + 1], v[i * 4 + 2], v[i * 4 + 3]])
                })
            })
            .collect();
        Ok(Some(result))
    }
    pub fn recover(&mut self) -> Result<(), Error> {
        self.device.recover()?;
        for set in self.quarantined.drain(..) {
            self.pool.recycle(set);
        }
        Ok(())
    }
}
