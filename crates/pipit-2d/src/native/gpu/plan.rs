use super::*;
#[derive(Default)]
pub(super) struct Plan {
    pub(super) view: Option<View>,
    pub(super) instances: u32,
    pub(super) present: Option<u64>,
    pub(super) destination: Option<(u64, u64)>,
}
impl Plan {
    pub(super) fn redirect(
        &mut self,
        destination: (u64, u64),
        commands: &[FrameCommand],
    ) -> Result<(), Error> {
        let view = self.view.ok_or(INVALID)?;
        if view.camera.load() == LoadOp::Load
            || view.camera_id == destination.0
            || commands
                .iter()
                .any(|c| matches!(c, FrameCommand::Capture(_) | FrameCommand::Present(_)))
        {
            return Err(INVALID);
        }
        self.destination = Some(destination);
        Ok(())
    }
    pub(super) fn attachment(&self, view: View) -> View {
        match self.destination {
            Some((camera_id, generation)) => View {
                camera_id,
                generation,
                ..view
            },
            None => view,
        }
    }
    pub(super) fn gather(&self, commands: &[FrameCommand<'_>], stream: &mut Vec<QuadInstance>) {
        stream.clear();
        stream.reserve(self.instances as usize);
        for cmd in commands {
            if let FrameCommand::Quads { scene, .. } = cmd {
                stream.extend_from_slice(scene.instances);
            }
        }
    }
    pub(super) fn parse(
        commands: &[FrameCommand<'_>],
        queue: &CaptureQueue,
        window: bool,
        clips: Option<&[Scissor]>,
    ) -> Result<Self, Error> {
        let mut custom = 0;
        use FrameCommand::*;
        let mut plan = Self::default();
        let mut queued = queue.queued();
        let (mut open, mut tail) = (false, false);
        for &cmd in commands {
            if plan.present.is_some() {
                return Err(INVALID);
            }
            match cmd {
                UploadTexture(_) | UploadBuffer { .. } | Compute { .. } if !open && !tail => (),
                Begin(view) if !open && !tail => {
                    plan.view = Some(view);
                    open = true;
                }
                Quads { scene, .. } if open => {
                    let view = plan.view.ok_or(INVALID)?;
                    if view.key.projection != Projection::Ortho
                        || if clips.is_some() {
                            scene.camera.target() != view.camera.target()
                        } else {
                            scene.camera != view.camera
                        }
                    {
                        return Err(INVALID);
                    }
                    let mut next = 0u32;
                    for b in scene.batches {
                        if b.first_instance != next || b.count == 0 {
                            return Err(INVALID);
                        }
                        next = next.checked_add(b.count).ok_or(INVALID)?;
                    }
                    if next as usize != scene.instances.len() {
                        return Err(INVALID);
                    }
                    plan.instances = plan
                        .instances
                        .checked_add(next)
                        .filter(|&n| n <= u32::MAX / size_of::<QuadInstance>() as u32)
                        .ok_or(INVALID)?;
                }
                Mesh(MeshDraw { material, .. }) if open && material.shader != 0 => {}
                Custom { material, .. } if open && material.shader != 0 => {
                    if let Some(clips) = clips {
                        let clip = *clips.get(custom).ok_or(INVALID)?;
                        plan.view
                            .ok_or(INVALID)?
                            .camera
                            .with_scissor(clip)
                            .ok_or(INVALID)?;
                        custom += 1;
                    }
                }
                Resolve if open => {
                    open = false;
                    tail = true;
                }
                Capture(id) if !open && queued.next() == Some(id) => tail = true,
                Present(id) if !open && window => plan.present = Some(id),
                _ => return Err(INVALID),
            }
        }
        if open || clips.is_some_and(|c| c.len() != custom) {
            return Err(INVALID);
        }
        Ok(plan)
    }
}
