use super::*;

// Keep presentation out of the device bound for headless callers.
trait Route<G: GpuDevice> {
    fn available(&self) -> bool;
    fn record(
        self,
        gpu: &mut G,
        image: Option<g::GpuTextureId>,
        encode: impl FnOnce(&mut dyn GpuFrame) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error>;
}
struct Offscreen;
impl<G: GpuDevice> Route<G> for Offscreen {
    fn available(&self) -> bool {
        false
    }
    fn record(
        self,
        gpu: &mut G,
        _: Option<g::GpuTextureId>,
        encode: impl FnOnce(&mut dyn GpuFrame) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        let _ = gpu.frame(|f| encode(f))?;
        Ok(Ok(false))
    }
}
impl<G: PresentDevice> Route<G> for Option<&mut G::Target<'_>> {
    fn available(&self) -> bool {
        self.is_some()
    }
    fn record(
        self,
        gpu: &mut G,
        image: Option<g::GpuTextureId>,
        encode: impl FnOnce(&mut dyn GpuFrame) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        if let (Some(image), Some(window)) = (image, self) {
            gpu.frame_and_present(window, image, |f| encode(f))
        } else {
            Offscreen.record(gpu, None, encode)
        }
    }
}
impl<G: PresentDevice> Submitter<'_, '_, G> {
    /// Commands describe one camera or upload/capture-only work. Poll the
    /// resulting receipt to consume its downloads. Present is always last.
    pub fn submit(
        &mut self,
        commands: &[FrameCommand<'_>],
        window: Option<&mut G::Target<'_>>,
    ) -> Result<RenderReceipt, Error> {
        let token = self.reserve().ok_or(INVALID)?;
        self.submit_reserved(token, commands, window)
    }
    pub fn submit_reserved(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        window: Option<&mut G::Target<'_>>,
    ) -> Result<RenderReceipt, Error> {
        self.execute(token, commands, window, None, None)
    }
}
impl<G: PresentDevice> ReserveSubmission for Submitter<'_, '_, G> {
    fn reserve(&mut self) -> Option<SubmissionToken> {
        self.queue.reserve()
    }
}
impl<G: GpuDevice> Submitter<'_, '_, G> {
    pub fn submit_offscreen(
        &mut self,
        commands: &[FrameCommand<'_>],
    ) -> Result<RenderReceipt, Error> {
        let token = self.reserve_offscreen().ok_or(INVALID)?;
        self.execute(token, commands, Offscreen, None, None)
    }
    /// Clear and draw a logical view directly into a different attachment.
    /// Reject an active source. Only the destination is addressable for sampling. The
    /// submission receipt and instance stream still belong to the drawn view.
    pub fn submit_into(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        destination: (u64, u64),
    ) -> Result<RenderReceipt, Error> {
        self.execute(token, commands, Offscreen, None, Some(destination))
    }
    /// A single target with one scissor per custom draw, in paint order.
    /// Quad segments keep their own orthographic projections and batch clips.
    pub fn submit_clipped(
        &mut self,
        commands: &[FrameCommand<'_>],
        clips: &[Scissor],
    ) -> Result<RenderReceipt, Error> {
        let token = self.reserve_offscreen().ok_or(INVALID)?;
        self.execute(token, commands, Offscreen, Some(clips), None)
    }
    fn execute(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        window: impl Route<G>,
        clips: Option<&[Scissor]>,
        destination: Option<(u64, u64)>,
    ) -> Result<RenderReceipt, Error> {
        let id = self.queue.claim(token).ok_or(INVALID)?;
        let mut plan = Plan::parse(commands, &self.captures, window.available(), clips)?;
        if let Some(destination) = destination {
            if plan
                .view
                .is_some_and(|view| self.has_target(view.camera_id))
            {
                return Err(Error::Graphics(
                    "redirect source still has an active attachment",
                ));
            }
            plan.redirect(destination, commands)?;
        }
        let before = self.stats().submitted;
        let done = self.gpu.completed(false)?;
        self.pool.collect(self.gpu, done);
        self.assets.reset(self.gpu, &self.textures);
        let mut r = RenderReceipt {
            owner: self.queue.owner,
            ..Default::default()
        };
        if let Err(error) = self.record(commands, &plan, &mut r, clips, window) {
            self.assets.rollback(self.gpu, &plan, &r);
            self.reads.rollback(self.gpu);
            self.pool.rollback(self.gpu);
            return Err(error);
        }
        self.pool.commit(before);
        self.assets.finish(self.gpu, &mut self.textures, &plan, &r);
        r.camera_id = plan.view.map(|v| v.camera_id);
        r.view_submitted = plan.view.is_some();
        let after = self.stats().submitted;
        if after > before {
            r.submission = after;
            r.submitted = true;
            if let Some(view) = plan.view {
                r.bind_view(id, view);
            }
        }
        self.reads.commit(&mut self.captures, r.submission)?;
        self.pool.stats(&mut r);
        self.assets.stats(&mut r);
        Ok(r)
    }

    fn record(
        &mut self,
        commands: &[FrameCommand<'_>],
        plan: &Plan,
        r: &mut RenderReceipt,
        clips: Option<&[Scissor]>,
        window: impl Route<G>,
    ) -> Result<(), Error> {
        use FrameCommand::*;
        self.prepare(commands, plan)?;
        let mut clips = clips.unwrap_or_default().iter();
        let image = plan
            .present
            .map(|camera| self.pool.get(camera).ok_or(UNKNOWN).map(|t| t.output()))
            .transpose()?;
        let record = |frame: &mut dyn GpuFrame| {
            self.assets.upload(frame, &self.textures, r)?;
            let quads = if plan.instances > 0 {
                Some(
                    self.assets
                        .instances(frame, plan.view.ok_or(INVALID)?.camera_id, r)?,
                )
            } else {
                None
            };
            let mut encoder = Encoder {
                quads,
                base: 0,
                pool: &self.pool,
                assets: &self.assets,
                programs: &self.programs,
                receipt: r,
            };
            let mut pass = None;
            for &cmd in commands {
                match cmd {
                    UploadBuffer { id, offset, data } => {
                        frame.write_buffer(self.assets.buffer(id)?, offset, data)?;
                        encoder.receipt.uploaded_buffers += 1;
                    }
                    Compute {
                        kernel,
                        groups,
                        bindings,
                    } => encoder.compute(frame, kernel, groups, bindings)?,
                    Begin(view) => {
                        let camera = plan.attachment(view).camera_id;
                        pass = Some(Pass {
                            view,
                            target: self.pool.get(camera).ok_or(UNKNOWN)?,
                            drawn: false,
                        })
                    }
                    Quads { scene, textures } => {
                        encoder.quads(frame, pass.as_mut().ok_or(INVALID)?, scene, textures)?
                    }
                    Mesh(mesh) => {
                        let p = pass.as_mut().ok_or(INVALID)?;
                        let stream = encoder.mesh(p.view, mesh)?;
                        encoder.draw(frame, p, mesh.material, stream)?;
                    }
                    Custom {
                        material,
                        vertices,
                        instances,
                    } => {
                        let p = pass.as_mut().ok_or(INVALID)?;
                        let stream = g::DrawStream::procedural(
                            vertices,
                            instances,
                            rect(
                                clips
                                    .next()
                                    .copied()
                                    .unwrap_or_else(|| p.view.camera.scissor()),
                            ),
                        );
                        encoder.draw(frame, p, material, stream)?;
                    }
                    Resolve => pass.take().ok_or(INVALID)?.finish(frame, &self.store)?,
                    _ => (),
                }
            }
            self.reads.encode(frame)
        };
        match window.record(self.gpu, image, record)? {
            Ok(presented) => r.presented = presented,
            Err(_) => r.presentation_failed = true,
        }
        Ok(())
    }
    fn prepare(&mut self, commands: &[FrameCommand<'_>], plan: &Plan) -> Result<(), Error> {
        use FrameCommand::*;
        if let Some(view) = plan.view {
            self.pool.stage(self.gpu, plan.attachment(view))?;
            plan.gather(commands, &mut self.assets.quads);
            self.assets.prepare_instances(self.gpu, view.camera_id)?;
        }
        for &cmd in commands {
            match cmd {
                UploadTexture(id) => self.assets.prepare(self.gpu, &mut self.textures, id)?,
                Quads { scene, textures } => {
                    for b in scene.batches {
                        self.programs
                            .prepare(self.gpu, plan.view.ok_or(INVALID)?, 0, b.blend)?;
                        if let ImageSource::Texture(id) =
                            *textures.get(b.texture_slot as usize).ok_or(UNKNOWN)?
                        {
                            self.assets.prepare(self.gpu, &mut self.textures, id)?;
                        }
                    }
                }
                Mesh(MeshDraw { material, .. }) | Custom { material, .. } => {
                    self.programs.prepare(
                        self.gpu,
                        plan.view.ok_or(INVALID)?,
                        material.shader,
                        material.blend,
                    )?;
                    for binding in material.vertex.iter().chain(material.fragment) {
                        self.prepare_sample(*binding)?;
                    }
                }
                Compute { bindings, .. } => {
                    for &b in bindings {
                        self.prepare_sample(b)?;
                    }
                }
                Capture(id) => {
                    self.reads
                        .prepare(self.gpu, &self.captures, &self.pool, &self.assets, id)?
                }
                Present(id) => {
                    let t = self.pool.get(id).ok_or(UNKNOWN)?;
                    if t.view.key.format != TextureFormat::Rgba8Unorm {
                        return Err(INVALID);
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
    fn prepare_sample(&mut self, b: Binding<'_>) -> Result<(), Error> {
        if let Binding::Sampled(_, ImageSource::Texture(id)) = b {
            self.assets.prepare(self.gpu, &mut self.textures, id)?;
        }
        Ok(())
    }
}
