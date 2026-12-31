use super::*;
use std::collections::VecDeque;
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
        mut config: DeviceConfig,
    ) -> Result<Self, Error> {
        let threads = kernel.0.layout().workgroup()[0] as usize;
        if !(1..=8).contains(&frames)
            || !(1..=65536).contains(&capacity)
            || !capacity.is_multiple_of(threads)
            || capacity / threads > 65535
        {
            return Err(Error::InvalidLimits);
        }
        config.transfer.max_bytes = config
            .transfer
            .max_bytes
            .max((capacity as u32 * 32).next_multiple_of(512));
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
        let ready = if wait {
            self.device.map_readback_wait(front.slot, &mut data)?;
            true
        } else {
            self.device.map_readback(front.slot, &mut data)?
        };
        if !ready {
            return Ok(None);
        }
        self.device.release_readback(front.slot)?;
        let p = self
            .queue
            .pop_front()
            .ok_or(Error::Graphics("missing FIFO slot"))?;
        self.pool.recycle(p.set);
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
