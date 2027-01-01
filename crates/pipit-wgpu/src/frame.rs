use super::*;
use binding::Arena;
#[cfg(test)]
mod tests;
use std::{marker::PhantomData, sync::atomic::Ordering};

#[derive(Default)]
pub(crate) struct Flight {
    pub uniforms: Vec<w::Buffer>,
    pub indices: upload::Indices,
    pub upload: Option<w::Buffer>,
    pub staging: Vec<w::Buffer>,
    pub captures: Vec<readback::Shared>,
    pub serial: u64,
    pub index: Option<w::SubmissionIndex>,
}
impl Flight {
    pub fn retire(&mut self, done: u64, stats: &mut GraphicsStats) {
        if self.serial != 0 && self.serial <= done {
            stats.released_transient_sets += self.staging.len() as u64;
            self.staging.clear();
            self.captures.clear();
            self.index = None;
            self.serial = 0;
        }
    }
}
struct Encoded {
    command: w::CommandBuffer,
    allocated: usize,
    reused: u64,
    render_passes: u64,
    mip_passes: u64,
}
pub(crate) enum Op {
    Copy(Copy),
    Indices {
        location: upload::Placement,
        offset: u64,
        data: Vec<u8>,
    },
    Render(render::Batch),
    Compute(Rc<Compute>, binding::Bound, [u32; 3]),
    Mipmap(w::Texture, TextureFormat),
}
/// An invariant transaction brand prevents frames from being exchanged even
/// between nested sessions. All lowered operations own their input data.
pub struct Frame<'f, 'tx> {
    pub(crate) dev: &'f mut GraphicsDevice,
    pub(crate) journal: Journal,
    pub(crate) ops: Vec<Op>,
    slot: usize,
    pub(crate) arena: Arena,
    pub(crate) pending: Vec<binding::Pending>,
    index_bytes: u64,
    failed: bool,
    uncertain: bool,
    transfer_bytes: u32,
    uploads: u64,
    plan: upload::Plan,
    pub(crate) readbacks: Vec<readback::Shared>,
    brand: PhantomData<fn(&'tx ()) -> &'tx ()>,
}
impl<'f, 'tx> Frame<'f, 'tx> {
    pub(crate) fn begin(dev: &'f mut GraphicsDevice) -> Result<Self, Error> {
        dev.gpu.check()?;
        if dev.stats.recovery_required {
            return Err(Error::RecoveryRequired);
        }
        dev.completed(false)?;
        let slot = dev.stats.submitted as usize % 2;
        if let Some(index) = dev.flights[slot].index.clone() {
            dev.gpu.poll(w::PollType::Wait {
                submission_index: Some(index),
                timeout: None,
            })?;
            dev.completed(false)?;
        }
        // Discard transients from a previous encode that never reached submit.
        if dev.flights[slot].index.is_some() {
            return Err(driver(
                "retire staging",
                "submission completion not observed",
            ));
        }
        dev.flights[slot].staging.clear();
        Ok(Self {
            plan: upload::Plan::new(dev.config),
            dev,
            slot,
            arena: Arena::default(),
            pending: Vec::new(),
            index_bytes: 0,
            journal: Default::default(),
            ops: Vec::new(),
            failed: false,
            uncertain: false,
            transfer_bytes: 0,
            uploads: 0,
            readbacks: Vec::new(),
            brand: PhantomData,
        })
    }
    pub(crate) fn step<T>(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.failed {
            return Err(Error::Graphics("transaction already failed"));
        }
        let result = run(self);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    pub(crate) fn charge(
        &mut self,
        bytes: usize,
        physical: u64,
    ) -> Result<upload::Placement, Error> {
        let bytes = u32::try_from(bytes).map_err(|_| Error::InvalidLimits)?;
        self.transfer_bytes = self
            .transfer_bytes
            .checked_next_multiple_of(512)
            .and_then(|n| n.checked_add(bytes))
            .filter(|n| *n <= self.dev.config.transfer.max_bytes && bytes > 0)
            .ok_or(Error::Graphics("frame transfer capacity exceeded"))?;
        let placement = self.plan.reserve(physical)?;
        self.uploads += 1;
        Ok(placement)
    }
    pub(crate) fn anonymous(&mut self, data: &[u8]) -> Result<BufferRange, Error> {
        let size = (data.len() as u64).next_multiple_of(4);
        let location = self.charge(data.len(), size)?;
        let offset = self.index_bytes;
        self.index_bytes = offset
            .checked_add(size)
            .filter(|&n| n <= self.dev.gpu.limits.max_buffer_size)
            .ok_or(Error::InvalidLimits)?;
        self.ops.push(Op::Indices {
            location,
            offset,
            data: transfer::padded(data),
        });
        Ok(BufferRange {
            buffer: 0,
            capacity: self.index_bytes as u32,
            offset: offset as u32,
            bytes: data.len() as u32,
        })
    }
    pub(crate) fn submit(self) -> Result<Receipt, Error> {
        if self.ops.is_empty() && !self.failed {
            return Ok(Receipt::Idle);
        }
        self.submit_with(|_| Ok(None)).map(|(receipt, _)| receipt)
    }
    fn encode(&mut self) -> Result<Encoded, Error> {
        let dev = &mut *self.dev;
        let slot = &mut dev.flights[self.slot];
        let pages = self.arena.preflight(&mut self.plan)?;
        self.arena.prepare(
            &dev.gpu,
            &mut slot.uniforms,
            &mut dev.groups,
            &mut dev.metrics,
        )?;
        let resolved = self
            .pending
            .drain(..)
            .map(|g| g.resolve(&dev.gpu, &slot.uniforms, &mut dev.groups, &mut dev.metrics))
            .collect::<Result<Vec<_>, _>>()?;
        // Creating an INDEX buffer enqueues a tail clear in wgpu-core. Never
        // do it before all validation, including uniform staging, has passed.
        let indices =
            slot.indices
                .prepare(&dev.gpu, self.index_bytes, dev.config.transfer.max_bytes)?;
        let mut staging =
            upload::Uploads::new(&dev.gpu, dev.config.transfer.baseline, slot.upload.take());
        let mut render_passes = 0;
        let mut mip_passes = 0;
        let command =
            dev.gpu
                .scoped("encode and finish transaction", || -> Result<_, Error> {
                    let mut encoder = dev.gpu.device.create_command_encoder(&Default::default());
                    self.arena
                        .encode(&slot.uniforms, pages, &mut staging, &mut encoder)?;
                    for op in &self.ops {
                        match op {
                            Op::Copy(copy) => copy.encode(&mut encoder, &dev.gpu, &mut staging)?,
                            Op::Indices {
                                location,
                                offset,
                                data,
                            } => {
                                let (stage, local) = staging.put(*location, data, None)?;
                                encoder.copy_buffer_to_buffer(
                                    &stage,
                                    local,
                                    indices.ok_or(Error::InvalidLimits)?,
                                    *offset,
                                    data.len() as u64,
                                );
                            }
                            Op::Render(batch) => {
                                batch.encode(&mut encoder, &resolved, indices)?;
                                render_passes += 1;
                            }
                            Op::Compute(p, groups, grid) => {
                                let mut pass = encoder.begin_compute_pass(&Default::default());
                                pass.set_pipeline(&p.pipeline);
                                for &group in groups {
                                    let (i, g, offsets) = &resolved[group];
                                    pass.set_bind_group(*i, g, offsets);
                                }
                                pass.dispatch_workgroups(grid[0], grid[1], grid[2]);
                            }
                            Op::Mipmap(texture, format) => {
                                mip_passes +=
                                    dev.mips.encode(&dev.gpu, &mut encoder, texture, *format)?;
                            }
                        }
                    }
                    let (baseline, transient) = staging.finish();
                    slot.upload = baseline;
                    slot.staging = transient;
                    Ok(encoder.finish())
                })??;
        Ok(Encoded {
            command,
            allocated: staging.allocated,
            reused: staging.reused,
            render_passes,
            mip_passes,
        })
    }
    pub(crate) fn submit_with(
        mut self,
        acquire: impl FnOnce(&Native) -> Result<Option<(w::CommandBuffer, w::SurfaceTexture)>, Error>,
    ) -> Result<(Receipt, Result<bool, Error>), Error> {
        if self.failed {
            return Err(Error::Graphics("transaction already failed"));
        }
        let serial = self
            .dev
            .stats
            .submitted
            .checked_add(1)
            .ok_or(Error::Graphics("submission serial exhausted"))?;
        let Encoded {
            command,
            allocated,
            reused,
            render_passes,
            mip_passes,
        } = self.encode()?;
        let dev = &mut *self.dev;
        let slot = &mut dev.flights[self.slot];
        // No application work or scene encoding happens while holding a drawable.
        let (present, drawable) = match acquire(&dev.gpu) {
            Ok(Some((cmd, drawable))) => (Some(cmd), Ok(Some(drawable))),
            Ok(None) => (None, Ok(None)),
            Err(error) => (None, Err(error)),
        };
        if self.ops.is_empty() && present.is_none() {
            return Ok((Receipt::Idle, drawable.map(|_| false)));
        }
        // Native wgpu returns None only when no submission started. A successful
        // index plus an error is ambiguous and must quarantine the journal.
        let mut index = None;
        let outcome = dev.gpu.scoped("submit transaction", || {
            index = match present {
                Some(blit) => dev.gpu.queue.submit([command, blit]),
                None => dev.gpu.queue.submit([command]),
            };
        });
        if index.is_none() {
            return match outcome {
                Err(e) => Err(e),
                Ok(()) => Err(Error::Graphics("submission did not start")),
            };
        }
        self.uncertain = true;
        let index = index.ok_or(Error::RecoveryRequired)?;
        slot.captures.clone_from(&self.readbacks);
        slot.serial = serial;
        slot.index = Some(index);
        dev.stats.allocated_sets += allocated;
        dev.stats.reused_sets += reused;
        dev.stats.transient_sets += slot.staging.len() as u64;
        dev.stats.submitted = serial;
        let done = dev.done.clone();
        if let Err(e) = dev.gpu.track_submission(outcome, move || {
            done.fetch_max(serial, Ordering::Release);
        }) {
            dev.stats.recovery_required = true;
            return Err(e);
        }
        for slot in &self.readbacks {
            if readback::submitted(slot, serial).is_err() {
                dev.stats.recovery_required = true;
                return Err(Error::RecoveryRequired);
            }
        }
        dev.stats.uploads += self.uploads;
        dev.stats.downloads += self.readbacks.len() as u64;
        dev.metrics.render_passes += render_passes;
        dev.metrics.mip_passes += mip_passes;
        self.journal.commit();
        self.readbacks.clear();
        self.uncertain = false;
        // From here on even a presentation error cannot undo the scene.
        let presented = drawable.and_then(|d| match d {
            Some(d) => dev
                .gpu
                .scoped("present drawable", || dev.gpu.queue.present(d))
                .map(|()| true),
            None => Ok(false),
        });
        Ok((Receipt::OffscreenSubmitted, presented))
    }
}
impl Drop for Frame<'_, '_> {
    fn drop(&mut self) {
        self.journal.rollback(self.uncertain);
        for slot in &self.readbacks {
            readback::abort(slot, self.uncertain);
        }
    }
}
impl GpuFrame for Frame<'_, '_> {
    fn write_buffer(&mut self, id: GpuBufferId, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.step(|f| f.upload_buffer(id, offset, data))
    }
    fn write_texture(&mut self, id: GpuTextureId, data: &[u8]) -> Result<(), Error> {
        self.step(|f| {
            let size = f.dev.resources.images.get(id.key())?.desc.size;
            f.upload_texture(id, Rect::full(size), data)
        })
    }
    fn patch_texture(&mut self, id: GpuTextureId, rect: Rect, data: &[u8]) -> Result<(), Error> {
        self.step(|f| f.upload_texture(id, rect, data))
    }
    fn attachment_pass(&mut self, targets: RenderTargets) -> Result<(), Error> {
        self.step(|f| f.attach(targets))
    }
    fn custom_pass(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error> {
        self.step(|f| f.draw(id, targets, pass))
    }
    fn dispatch(
        &mut self,
        id: ComputePipelineId,
        dispatch: &ComputeDispatch<'_>,
    ) -> Result<(), Error> {
        self.step(|f| {
            let p = f.dev.resources.compute.get(id.key())?.clone();
            dispatch.validate(&p.layout)?;
            if dispatch
                .groups
                .iter()
                .any(|n| *n > f.dev.gpu.limits.max_compute_workgroups_per_dimension)
            {
                return Err(Error::InvalidDispatch);
            }
            let bound = f.bindings(&p.groups, &p.layout, dispatch.bindings, &[], &p.formats)?;
            f.ops.push(Op::Compute(p, bound, dispatch.groups));
            Ok(())
        })
    }
    fn download_region(
        &mut self,
        id: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        self.step(|f| f.download_image(id, rect, dst))
    }
    fn download_buffer(&mut self, range: BufferRange, dst: ReadbackId) -> Result<(), Error> {
        self.step(|f| f.download_bytes(range, dst))
    }
}
